//! The emulator as a WebAssembly module, called by web/worker.js.
//!
//! The interface is plain numbers and byte buffers, so that no binding generator is needed. Calls
//! that return bytes leave them in one output buffer, valid until the next call.

use bb5_core::controls::CONTROLS;
use bb5_core::frontend::{self, describe, Line, Looks, Pace, Resumed, Slots};
use bb5_core::net::files::Basket;
use bb5_core::microphone::{Clip, Converter};
use bb5_core::mms;
use bb5_core::network::{Network, Settings};
use bb5_core::sim::Sim;
use bb5_core::soc::scene::Picture;
use bb5_core::soc::sd::Card;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::{Machine, Stop};
use bb5_fw::Package;
use std::cell::RefCell;
use std::collections::BTreeSet;

#[derive(Default)]
struct Module {
    machine: Option<Machine>,
    pace: Pace,
    output: Vec<u8>,
    /// The memory card and the SIM card while they are not in the phone.
    outside: Slots,
    /// A card on its way in, piece by piece.
    arriving: Option<Card>,
    /// Pieces handed out for storage by the last `card_changes`.
    storing: BTreeSet<u32>,
    /// What the microphone hears: a recording, or else what the page sends.
    clip: Option<Clip>,
    converter: Converter,
    /// Files that the phone can open in its browser.
    shared: Basket,
    /// Files for the next message to the phone, with their names.
    enclosed: Vec<(String, Vec<u8>)>,
}

/// The most of them, in bytes.
const SHARED: usize = 64 << 20;

impl Module {
    fn card(&mut self) -> Option<&mut Card> {
        self.machine.as_mut().and_then(|m| m.soc.mmc.card.as_mut()).or(self.outside.card.as_mut())
    }

    fn sim(&mut self) -> Option<&mut Sim> {
        self.machine.as_mut().and_then(|m| m.soc.simif.sim.as_mut()).or(self.outside.sim.as_mut())
    }

    /// Start the phone again after a change to what is in its slots.
    fn change(&mut self, change: impl FnOnce(&mut Slots, &mut Slots)) {
        let Some(machine) = &mut self.machine else { return };
        let mut slots = Slots::take(machine);
        change(&mut slots, &mut self.outside);
        frontend::restart_with(machine, slots);
    }

    fn network<T>(&mut self, act: impl FnOnce(&mut Network, u64) -> T) -> Option<T> {
        self.machine.as_mut().map(|m| m.soc.with_network(act))
    }

    /// Let the phone have the shared files as they are now.
    fn share(&mut self) {
        if let Some(machine) = &mut self.machine {
            let files = Some(self.shared.clone()).filter(|s| !s.0.is_empty());
            machine.soc.dsp.network.gsm.packet.net.web.files = files.map(|f| Box::new(f) as _);
        }
    }

    /// 1, or 0 with a message in the output.
    fn result(&mut self, result: Result<Vec<u8>, String>) -> u32 {
        let (output, ok) = result.map_or_else(|e| (e.into_bytes(), 0), |v| (v, 1));
        self.output = output;
        ok
    }
}

thread_local!(static MODULE: RefCell<Module> = RefCell::default());

fn with<T>(f: impl FnOnce(&mut Module) -> T) -> T {
    MODULE.with(|m| f(&mut m.borrow_mut()))
}

/// Room for `length` bytes from JavaScript; the call it is passed to frees it.
#[no_mangle]
pub extern "C" fn allocate(length: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; length].into_boxed_slice()) as *mut u8
}

/// # Safety
/// `at` must come from `allocate(length)` and must not be used again.
unsafe fn take(at: *mut u8, length: usize) -> Vec<u8> {
    Vec::from(Box::from_raw(std::ptr::slice_from_raw_parts_mut(at, length)))
}

#[no_mangle]
pub extern "C" fn output() -> *const u8 {
    with(|m| m.output.as_ptr())
}

#[no_mangle]
pub extern "C" fn output_length() -> usize {
    with(|m| m.output.len())
}

/// The key layout, a line each: name, label, left, top, width, height.
#[no_mangle]
pub extern "C" fn controls() {
    let lines = CONTROLS.iter().map(|c| {
        let [x, y, w, h] = c.place;
        format!("{}\t{}\t{x}\t{y}\t{w}\t{h}\n", c.name, c.label)
    });
    with(|m| m.output = lines.collect::<String>().into_bytes());
}

/// Put a phone together from a firmware zip; `load` or `switch_on` comes next. The cards of the phone
/// before it are now outside. Returns 1, or 0 with a message in the output.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn start(zip: *mut u8, length: usize) -> u32 {
    let zip = take(zip, length);
    let machine = || -> Result<(Machine, String), String> {
        let package = Package::from_zip(&zip).map_err(|e| e.to_string())?;
        let set = package.select(None).ok_or("this file holds no complete firmware")?;
        let flash = set.flash(64 << 20).map_err(|e| e.to_string())?;
        Ok((Machine::new(flash.bytes), set.version.clone()))
    };
    let result = machine();
    with(|m| {
        m.pace = Pace::default();
        match result {
            Ok((mut machine, version)) => {
                if let Some(old) = &mut m.machine {
                    machine.soc.i2c.camera.scene = std::mem::take(&mut old.soc.i2c.camera.scene);
                    let old = Slots::take(old);
                    m.outside.card = old.card.or(m.outside.card.take());
                    m.outside.sim = old.sim.or(m.outside.sim.take());
                }
                m.machine = Some(machine);
                m.share();
                m.output = version.into_bytes();
                1
            }
            Err(e) => {
                m.output = e.into_bytes();
                0
            }
        }
    })
}

/// Catch up with real time, working for at most `limit` ms. Returns 0
/// while the phone runs, 1 when it is off and 2 when it crashed, with a message in the output.
#[no_mangle]
pub extern "C" fn run(limit: f64) -> u32 {
    with(|m| match &mut m.machine {
        Some(machine) => {
            let stop = m.pace.run(machine, limit, now);
            if let Some(clip) = &mut m.clip {
                clip.play(&mut machine.soc);
            }
            report(&mut m.output, stop)
        }
        None => 0,
    })
}

/// Switch the phone off and on, whatever it was doing. Its flash and clock stay.
#[no_mangle]
pub extern "C" fn restart() {
    with(|m| {
        if let Some(machine) = &mut m.machine {
            machine.power_on();
            frontend::switch_on(machine);
        }
    })
}

#[no_mangle]
pub extern "C" fn switch_on() -> u32 {
    with(|m| match &mut m.machine {
        Some(machine) => {
            let stop = frontend::switch_on(machine);
            report(&mut m.output, stop)
        }
        None => 0,
    })
}

/// Run for a number of cycles, whatever time that takes.
#[no_mangle]
pub extern "C" fn run_exactly(cycles: f64) -> u32 {
    with(|m| match &mut m.machine {
        Some(machine) => {
            let mut left = cycles as u64;
            let mut stop = Stop::Budget;
            while left > 0 && stop == Stop::Budget {
                // A recording has to keep up with the phone.
                let slice = if m.clip.is_some() { left.min(CPU_HZ / 100) } else { left };
                stop = machine.run(slice);
                left -= slice;
                if let Some(clip) = &mut m.clip {
                    clip.play(&mut machine.soc);
                }
            }
            report(&mut m.output, stop)
        }
        None => 0,
    })
}

fn report(output: &mut Vec<u8>, stop: Stop) -> u32 {
    match describe(stop) {
        None => 0,
        Some(text) => {
            *output = text.into_bytes();
            1 + (stop != Stop::PowerOff) as u32
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn now() -> f64 {
    #[link(wasm_import_module = "env")]
    extern "C" {
        fn now() -> f64;
    }
    // SAFETY: a JavaScript clock without side effects.
    unsafe { now() }
}

#[cfg(not(target_arch = "wasm32"))]
fn now() -> f64 {
    0.0
}

/// Press or release a key, by its line in `controls`.
#[no_mangle]
pub extern "C" fn key(index: usize, down: u32) {
    with(|m| {
        if let (Some(machine), Some(control)) = (&mut m.machine, CONTROLS.get(index)) {
            control.key.set(machine, down != 0);
        }
    })
}

/// Virtual time in cycles.
#[no_mangle]
pub extern "C" fn cycles() -> f64 {
    with(|m| m.machine.as_ref().map_or(0.0, |m| m.soc.cycles as f64))
}

#[no_mangle]
pub extern "C" fn instructions() -> f64 {
    with(|m| m.machine.as_ref().map_or(0.0, |m| m.cpu.instructions as f64))
}

/// Half of the phone's fingerprint, the lower one first, as whole numbers of 64 bits do not fit.
#[no_mangle]
pub extern "C" fn fingerprint(half: u32) -> u32 {
    with(|m| m.machine.as_ref().map_or(0, |m| (m.fingerprint() >> (32 * (half & 1))) as u32))
}

/// A number that changes with the picture on a display: 0 main, 1 outer.
#[no_mangle]
pub extern "C" fn picture(display: usize) -> f64 {
    with(|m| {
        let panel = m.machine.as_ref().and_then(|m| m.soc.lcd.panels.get(display));
        panel.map_or(0.0, |p| p.changes as f64 * 2.0 + p.visible() as u8 as f64)
    })
}

/// How bright to show the displays in percent, plus 256 with the keypad lit, 512 while vibrating and 1024
/// with a charger plugged in, 2048 while the phone looks through its camera, 4096 while it listens to its microphone, and
/// from bit 16 what is left in the battery, in percent.
#[no_mangle]
pub extern "C" fn looks() -> u32 {
    with(|m| {
        let looks = m.machine.as_ref().map(Looks::of);
        looks.map_or(100, |l| l.screen as u32 | (l.keypad as u32) << 8 | (l.vibrating as u32) << 9 | (l.charger as u32) << 10 | (l.camera as u32) << 11 | (l.microphone as u32) << 12 | (l.battery as u32) << 16)
    })
}

/// What the phone's camera sees: a picture as RGBA, or a drawn landscape if it has no size.
///
/// # Safety
/// See `take`; the length is four times width times height.
#[no_mangle]
pub unsafe extern "C" fn show_camera(width: usize, height: usize, at: *mut u8) {
    let picture = Picture::new(width, height, &take(at, width * height * 4));
    with(|m| {
        if let Some(machine) = &mut m.machine {
            machine.soc.show_camera(picture);
        }
    })
}

/// Put the network in the output, a line each: 1 if it is on, strength in percent, name, and what it is
/// doing. Returns what the other end can do: 1 answer, 2 be busy, 4 hang up, 8 call the phone,
/// 16 text it.
#[no_mangle]
pub extern "C" fn network() -> u32 {
    with(|m| {
        let Some(machine) = &m.machine else { return 0 };
        let (settings, line) = (machine.soc.dsp.network.settings(), Line::of(machine));
        m.output = format!("{}\n{}\n{}\n{}", settings.on as u8, settings.strength, settings.name, line.text).into_bytes();
        line.answer as u32 | (line.busy as u32) << 1 | (line.hang_up as u32) << 2 | (line.ring as u32) << 3 | (line.texts as u32) << 4
    })
}

/// # Safety
/// See `take`; the name is UTF-8.
#[no_mangle]
pub unsafe extern "C" fn network_set(on: u32, strength: u32, name: *mut u8, length: usize) {
    let name = String::from_utf8_lossy(&take(name, length)).into_owned();
    with(|m| m.network(|n, _| n.set(Settings { on: on != 0, strength: strength.min(100) as u8, name })));
}

/// Call the phone from this number, or from a withheld one if it is empty.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn ring(number: *mut u8, length: usize) {
    let number = String::from_utf8_lossy(&take(number, length)).into_owned();
    with(|m| m.network(|n, now| n.ring(&number, now)));
}

/// A number that changes with the conversation in texts.
#[no_mangle]
pub extern "C" fn texts_changed() -> u32 {
    with(|m| m.machine.as_ref().map_or(0, |m| m.soc.dsp.network.news))
}

/// Put the conversation in the output. Every text ends with the byte 0x1e and has these parts, between
/// bytes 0x1f: 1 if from the phone, the other end, when in seconds from 1970-01-01 in local time, 0 if
/// it waits, 1 if it arrived, 2 if it did not, its number, and the words. Then come its files, each as
/// name and size with 0x1d between. New texts from the phone get `time`.
#[no_mangle]
pub extern "C" fn texts(time: f64) {
    with(|m| {
        let Some(machine) = &mut m.machine else { return };
        let network = &mut machine.soc.dsp.network;
        network.set_time(time as i64);
        let texts = network.texts().iter().map(|t| {
            let files: String = t.files.iter().map(|f| format!("\x1f{}\x1d{}", f.name, f.data.len())).collect();
            format!("{}\x1f{}\x1f{}\x1f{}\x1f{}\x1f{}{files}\x1e", t.sent as u8, t.who, t.time, t.fate as u8, t.id, t.words)
        });
        m.output = texts.collect::<String>().into_bytes();
    })
}

/// Send the phone a text from this number or name, or email from this address, which alone has a subject. Returns 1, or 0 with a message in the output.
///
/// # Safety
/// See `take`; all are UTF-8.
#[no_mangle]
pub unsafe extern "C" fn text(from: *mut u8, from_length: usize, subject: *mut u8, subject_length: usize, words: *mut u8, words_length: usize, time: f64) -> u32 {
    let from = String::from_utf8_lossy(&take(from, from_length)).into_owned();
    let subject = String::from_utf8_lossy(&take(subject, subject_length)).into_owned();
    let words = String::from_utf8_lossy(&take(words, words_length)).into_owned();
    with(|m| {
        let files = std::mem::take(&mut m.enclosed);
        let time = time as i64;
        let send = |n: &mut Network| match files.is_empty() {
            _ if from.contains('@') => n.mail(&from, &subject, &words, files, time),
            true => n.text(&from, &words, time),
            false => n.message(&from, &words, files, time),
        };
        let done = m.network(|n, _| send(n)).unwrap_or(Err("There is no phone."));
        m.result(done.map(|_| Vec::new()).map_err(Into::into))
    })
}

/// Put a file into the next text: a picture that fits the phone, or a tune.
///
/// # Safety
/// See `take`; the name is UTF-8.
#[no_mangle]
pub unsafe extern "C" fn text_enclose(name: *mut u8, name_length: usize, data: *mut u8, length: usize) {
    let name = String::from_utf8_lossy(&take(name, name_length)).into_owned();
    let data = take(data, length);
    with(|m| m.enclosed.push((name, data)))
}

/// Put a file of the text with this number in the output. Returns 0 if there is none, 1 if it is neither picture nor tune
/// by how it begins, 2 to 4 for JPEG, PNG and GIF pictures, and 5 to 10 for MIDI, AMR, WAV, MP3, AAC and M4A tunes.
#[no_mangle]
pub extern "C" fn text_file(id: u32, place: usize) -> u32 {
    with(|m| {
        let texts = m.machine.as_ref().map(|m| m.soc.dsp.network.texts());
        let file = texts.and_then(|t| t.iter().find(|t| t.id == id)?.files.get(place)).filter(|f| !f.data.is_empty());
        let Some(file) = file.cloned() else { return 0 };
        let kind = match mms::picture(&file.data) {
            Some("image/jpeg") => 2,
            Some("image/png") => 3,
            Some(_) => 4,
            None => mms::tune(&file.data).and_then(|(_, end)| ["mid", "amr", "wav", "mp3", "aac", "m4a"].iter().position(|e| *e == end)).map_or(1, |i| i as u32 + 5),
        };
        m.output = file.data;
        kind
    })
}

#[no_mangle]
pub extern "C" fn clear_texts() {
    with(|m| {
        m.network(|n, _| n.clear_texts());
    })
}

/// What the other end of a call does: 1 answers, 2 is busy, 4 hangs up.
#[no_mangle]
pub extern "C" fn far_end(what: u32) {
    with(|m| {
        m.network(|n, now| match what {
            1 => n.answer(),
            2 => n.busy(now),
            _ => n.hang_up(now),
        })
    });
}

#[no_mangle]
pub extern "C" fn charger(plugged: u32) {
    with(|m| {
        if let Some(machine) = &mut m.machine {
            machine.soc.set_charger(plugged != 0);
        }
    })
}

#[no_mangle]
pub extern "C" fn battery(percent: u32) {
    with(|m| {
        if let Some(machine) = &mut m.machine {
            machine.soc.cbus.battery.set_percent(percent);
        }
    })
}

/// Put a display's picture in the output, as RGBA.
#[no_mangle]
pub extern "C" fn draw(display: usize) {
    with(|m| {
        let Some(panel) = m.machine.as_ref().and_then(|m| m.soc.lcd.panels.get(display)) else { return };
        let light = panel.visible() as u32 * 0xff_ffff;
        m.output = panel.pixels.iter().flat_map(|p| ((p & light) << 8 | 0xff).to_be_bytes()).collect();
    })
}

/// Put the sound since the last call in the output: 48 kHz, stereo, 16 bits.
#[no_mangle]
pub extern "C" fn sound() {
    with(|m| {
        let Some(machine) = &mut m.machine else { return };
        m.output = machine.soc.take_sound().iter().flatten().flat_map(|s| s.to_le_bytes()).collect();
    })
}

/// Let the microphone hear a recording each time the phone listens, or no longer if it is empty.
///
/// # Safety
/// See `take`; the samples are mono, 32-bit floats at 48 kHz.
#[no_mangle]
pub unsafe extern "C" fn play_to_microphone(at: *mut u8, length: usize) {
    let samples = floats(&take(at, length)).map(|v| (v * 32768.0) as i16).collect::<Vec<_>>();
    with(|m| {
        m.clip = (!samples.is_empty()).then(|| Clip::new(samples));
        m.converter = Converter::default();
    })
}

/// What the microphone heard since the last call.
///
/// # Safety
/// See `take`; the samples are mono, 32-bit floats.
#[no_mangle]
pub unsafe extern "C" fn hear(at: *mut u8, length: usize, rate: u32) {
    let bytes = take(at, length);
    with(|m| {
        if let (Some(machine), None) = (&mut m.machine, &m.clip) {
            let sound = m.converter.convert(floats(&bytes), rate);
            machine.soc.hear(&sound);
        }
    })
}

fn floats(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Put new trace messages in the output, a line each.
#[no_mangle]
pub extern "C" fn trace() {
    with(|m| {
        let Some(machine) = &mut m.machine else { return };
        // Collected for the command line's report only; it would grow without end here.
        machine.soc.dsp.log.clear();
        let lines = std::mem::take(&mut machine.soc.trace.messages);
        m.output = lines.iter().map(|(channel, text)| format!("{channel:02x} {}\n", text.replace('\n', " "))).collect::<String>().into_bytes();
    })
}

/// Put the whole phone in the output.
#[no_mangle]
pub extern "C" fn save() {
    with(|m| {
        if let Some(machine) = &m.machine {
            m.output = machine.save();
        }
    })
}

/// Load what `save` made into a phone fresh from `start`, with the memory card in its slot if `card` is not 0,
/// and the SIM card if `sim` is not.
/// Returns 1 if it goes on, 2 with a message if it had to be switched on again, or 0 with a message if
/// it could not be used.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn load(at: *mut u8, length: usize, card: u32, sim: u32) -> u32 {
    let saved = take(at, length);
    with(|m| {
        let Some(machine) = &mut m.machine else { return 0 };
        let mut slots = Slots {
            card: if card != 0 { m.outside.card.take() } else { None },
            sim: if sim != 0 { m.outside.sim.take() } else { None },
        };
        let resumed = frontend::resume(machine, &saved, &mut slots);
        // What the phone did not take stays outside.
        m.outside.card = m.outside.card.take().or(slots.card);
        m.outside.sim = m.outside.sim.take().or(slots.sim);
        match resumed {
            Ok(Resumed::Continued) => 1,
            Ok(how) => {
                m.output = how.note().into();
                2
            }
            Err(e) => {
                m.output = e.to_string().into_bytes();
                0
            }
        }
    })
}

/// Where the card is: 0 there is none, 1 in the phone, 2 outside.
#[no_mangle]
pub extern "C" fn card_place() -> u32 {
    with(|m| match (&m.machine, &m.outside.card) {
        (Some(machine), _) if machine.soc.mmc.card.is_some() => 1,
        (_, Some(_)) => 2,
        _ => 0,
    })
}

#[no_mangle]
pub extern "C" fn card_bytes() -> f64 {
    with(|m| m.card().map_or(0.0, |c| c.bytes() as f64))
}

/// Put the card in the phone, or take it out; either way the phone starts again.
#[no_mangle]
pub extern "C" fn card_move(inside: u32) {
    with(|m| {
        m.change(|phone, outside| {
            let card = phone.card.take().or(outside.card.take());
            *(if inside != 0 { &mut phone.card } else { &mut outside.card }) = card;
        });
    })
}

/// Put the card in a phone that has not been switched on yet.
#[no_mangle]
pub extern "C" fn card_fit() {
    with(|m| {
        if let Some(machine) = &mut m.machine {
            machine.soc.mmc.card = m.outside.card.take();
        }
    })
}

/// Make an empty card, which replaces the one there is, outside. Returns 1, or 0 with a message.
#[no_mangle]
pub extern "C" fn card_blank() -> u32 {
    with(|m| {
        let made = bb5_card::blank(bb5_card::DEFAULT_BYTES).map(|card| {
            replace(m, card);
            Vec::new()
        });
        m.result(made)
    })
}

fn replace(m: &mut Module, card: Card) {
    if let Some(machine) = &mut m.machine {
        machine.soc.mmc.card = None;
    }
    m.outside.card = Some(card);
}

/// Start to receive a card of this size, with `card_piece` and then `card_arrived`. Returns 1, or 0
/// with a message.
#[no_mangle]
pub extern "C" fn card_arriving(bytes: f64) -> u32 {
    with(|m| {
        let card = Card::new(bytes as u64).and_then(|c| if c.bytes() as f64 == bytes { Ok(c) } else { Err("no memory card has exactly this size".into()) });
        let result = card.map(|c| {
            m.arriving = Some(c);
            Vec::new()
        });
        m.result(result)
    })
}

/// Part of the arriving card, from this byte on. Parts of zeros can be left out.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn card_piece(from: f64, at: *mut u8, length: usize) {
    let bytes = take(at, length);
    with(|m| {
        if let Some(card) = &mut m.arriving {
            card.write(from as u64, &bytes);
        }
    })
}

/// The arriving card replaces the one there is, outside. `stored` is not 0 if it came from storage.
#[no_mangle]
pub extern "C" fn card_arrived(stored: u32) {
    with(|m| {
        if let Some(mut card) = m.arriving.take() {
            if stored != 0 {
                card.take_changed();
            }
            replace(m, card);
        }
    })
}

/// Put the card's files in the output: a line with bytes free and in all, then for each file and
/// folder its size (nothing for a folder) and its path, with tabs between. Returns 1, or 0 with a message.
#[no_mangle]
pub extern "C" fn card_list() -> u32 {
    with(|m| {
        let Some(card) = m.card() else { return 0 };
        let mut list = || -> std::io::Result<Vec<u8>> {
            let (free, all) = bb5_card::space(card)?;
            let mut text = format!("{free}\t{all}\n");
            for e in bb5_card::list(card)? {
                text += &format!("{}\t{}\n", if e.folder { String::new() } else { e.bytes.to_string() }, e.path.replace(['\t', '\n'], " "));
            }
            Ok(text.into_bytes())
        };
        let list = list().map_err(|e| e.to_string());
        m.result(list)
    })
}

/// Put a file from the card in the output. Returns 1, or 0 with a message.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn card_read(path: *mut u8, length: usize) -> u32 {
    let path = String::from_utf8_lossy(&take(path, length)).into_owned();
    with(|m| {
        let Some(card) = m.card() else { return 0 };
        let data = bb5_card::read(card, &path).map_err(|e| format!("{path}: {e}"));
        m.result(data)
    })
}

/// Add a file to the card, in the folder for its kind. `time` is its date in seconds since 1970, local
/// time. If the card is in the phone, `card_move` must follow. Returns 1, or 0 with a message.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn card_add(name: *mut u8, name_length: usize, data: *mut u8, length: usize, time: f64) -> u32 {
    let name = String::from_utf8_lossy(&take(name, name_length)).into_owned();
    let data = take(data, length);
    with(|m| {
        let Some(card) = m.card() else { return 0 };
        let added = bb5_card::add(card, &bb5_card::place(&name), &data, bb5_card::date(time as i64));
        m.result(added.map(|()| Vec::new()).map_err(|e| format!("{name}: {e}")))
    })
}

/// Add a file, by its path, to those that the phone can open in its browser, or replace it. Returns 1, or
/// 0 with a message.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn share(path: *mut u8, path_length: usize, data: *mut u8, length: usize) -> u32 {
    let path = String::from_utf8_lossy(&take(path, path_length)).into_owned();
    let data = take(data, length);
    with(|m| {
        let others: usize = m.shared.0.iter().filter(|(p, _)| **p != path).map(|(_, d)| d.len()).sum();
        if others + data.len() > SHARED {
            return m.result(Err(format!("{path} does not fit into {} MB", SHARED >> 20)));
        }
        m.shared.0.insert(path, data.into());
        m.share();
        1
    })
}

/// The files that the phone can open in its browser, a line each: bytes, path.
#[no_mangle]
pub extern "C" fn shared() {
    with(|m| m.output = m.shared.0.iter().map(|(path, data)| format!("{}\t{path}\n", data.len())).collect::<String>().into_bytes());
}

#[no_mangle]
pub extern "C" fn unshare() {
    with(|m| {
        m.shared.0.clear();
        m.share();
    })
}

/// Put the numbers of the card's changed pieces in the output, 32 bits each, to be stored.
#[no_mangle]
pub extern "C" fn card_changes() {
    with(|m| {
        let changed = m.card().map(|c| c.take_changed()).unwrap_or_default();
        m.output = changed.iter().flat_map(|c| c.to_le_bytes()).collect();
        m.storing = changed;
    })
}

/// The changed pieces could not be stored; hand them out again next time.
#[no_mangle]
pub extern "C" fn card_not_stored() {
    with(|m| {
        let changed = std::mem::take(&mut m.storing);
        if let Some(card) = m.card() {
            card.mark_changed(changed);
        }
    })
}

/// Put a piece of the card in the output, or nothing if it is all zeros. A piece is 64 KB.
#[no_mangle]
pub extern "C" fn card_chunk(chunk: u32) {
    with(|m| {
        let piece = m.card().and_then(|c| c.chunk(chunk)).filter(|c| c.iter().any(|b| *b != 0)).map(<[u8]>::to_vec);
        m.output = piece.unwrap_or_default();
    })
}

/// Where the SIM card is: 0 there is none, 1 in the phone, 2 outside.
#[no_mangle]
pub extern "C" fn sim_place() -> u32 {
    with(|m| match (&m.machine, &m.outside.sim) {
        (Some(machine), _) if machine.soc.simif.sim.is_some() => 1,
        (_, Some(_)) => 2,
        _ => 0,
    })
}

/// Put the SIM card in the phone, or take it out; either way the phone starts again.
#[no_mangle]
pub extern "C" fn sim_move(inside: u32) {
    with(|m| {
        m.change(|phone, outside| {
            let sim = phone.sim.take().or(outside.sim.take());
            *(if inside != 0 { &mut phone.sim } else { &mut outside.sim }) = sim;
        })
    })
}

/// Put the SIM card in a phone that has not been switched on yet.
#[no_mangle]
pub extern "C" fn sim_fit() {
    with(|m| {
        if let Some(machine) = &mut m.machine {
            machine.soc.simif.sim = m.outside.sim.take();
        }
    })
}

/// Make a new SIM card, which replaces the one there is, outside.
#[no_mangle]
pub extern "C" fn sim_new() {
    with(|m| replace_sim(m, Sim::new()))
}

fn replace_sim(m: &mut Module, sim: Sim) {
    if let Some(machine) = &mut m.machine {
        machine.soc.simif.sim = None;
    }
    m.outside.sim = Some(sim);
}

/// Take a SIM card from `sim_bytes`, outside. Returns 1, or 0 with a message.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn sim_open(at: *mut u8, length: usize) -> u32 {
    let bytes = take(at, length);
    with(|m| {
        let sim = Sim::from_bytes(&bytes).map_err(|_| "the stored SIM card is damaged".to_string());
        let result = sim.map(|sim| {
            replace_sim(m, sim);
            Vec::new()
        });
        m.result(result)
    })
}

/// Put the SIM card in the output, to be stored.
#[no_mangle]
pub extern "C" fn sim_bytes() {
    with(|m| m.output = m.sim().map(|s| s.to_bytes()).unwrap_or_default())
}

/// Put the contacts on the SIM card in the output, a line each: place, name and number, with tabs between.
#[no_mangle]
pub extern "C" fn sim_contacts() {
    with(|m| {
        let contacts = m.sim().map(|s| s.contacts()).unwrap_or_default();
        let lines = contacts.iter().map(|c| format!("{}\t{}\t{}\n", c.place, c.name.replace(['\t', '\n', '\r'], " "), c.number));
        m.output = lines.collect::<String>().into_bytes();
    })
}

/// Add a contact. If the SIM card is in the phone, `sim_move` must follow, as after the next two.
/// Returns 1 with the name as stored, or 0 with a message.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn sim_add(name: *mut u8, name_length: usize, number: *mut u8, length: usize) -> u32 {
    let name = String::from_utf8_lossy(&take(name, name_length)).into_owned();
    let number = String::from_utf8_lossy(&take(number, length)).into_owned();
    with(|m| {
        let Some(sim) = m.sim() else { return 0 };
        let added = sim.add_contact(&name, &number);
        m.result(added.map(|c| c.name.into_bytes()).map_err(|why| why.to_string()))
    })
}

#[no_mangle]
pub extern "C" fn sim_remove(place: usize) {
    with(|m| m.sim().map(|s| s.remove_contact(place)));
}

/// Add everyone in a contacts file. Leaves a report in the output, and returns how many were added.
///
/// # Safety
/// See `take`.
#[no_mangle]
pub unsafe extern "C" fn sim_import(at: *mut u8, length: usize) -> u32 {
    let file = take(at, length);
    with(|m| {
        let Some(sim) = m.sim() else { return 0 };
        let report = sim.import(&file);
        m.output = report.to_string().into_bytes();
        report.added as u32
    })
}

/// Put the contacts in the output as a contacts file.
#[no_mangle]
pub extern "C" fn sim_export() {
    with(|m| m.output = m.sim().map(|s| s.export()).unwrap_or_default().into_bytes())
}

/// Give the new phone from `start` a date and time: seconds from 1970-01-01, in local time.
#[no_mangle]
pub extern "C" fn set_clock(local: f64) {
    with(|m| {
        if let Some(machine) = &mut m.machine {
            machine.set_clock(local as i64);
        }
    })
}

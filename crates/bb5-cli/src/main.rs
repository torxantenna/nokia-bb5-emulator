//! Headless runner: boots the firmware, prints its trace output and reports what is unmodelled.

use bb5_core::controls::Key;
use bb5_core::microphone::Clip;
use bb5_core::net::files::Folder;
use bb5_core::network::{Fate, Network, Settings};
use bb5_core::sim::Sim;
use bb5_core::soc::lcd::Panel;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::{Machine, Stop};
use bb5_fw::Package;
use bb5_gateway::Gateway;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: bb5 info ZIP
       bb5 --keys
       bb5 card new FILE [MEGABYTES] | list FILE | add FILE FROM [TO] | get FILE FROM [TO] | remove FILE NAME
       bb5 sim new FILE [SUBSCRIBER] | list FILE | add FILE NAME NUMBER | remove FILE PLACE | import FILE VCF | export FILE VCF
       bb5 run ZIP [--version 03.43] [--count N] [--break ADDR]... [--quiet]
                   [--io] [--exceptions] [--report] [--dump ADDR:WORDS]...
                   [--flash FILE] [--save-flash FILE] [--stuck READS] [--screens PREFIX]
                   [--calls ADDR,...] [--call-range LOW-HIGH] [--call-memory] [--after SECONDS] [--watch PHYSICAL,...] [--until-color RRGGBB]
                   [--pin NUMBER=LEVEL[@SECONDS]]... [--power SECONDS]
                   [--key NAME@SECONDS[:HELD]]... [--sound FILE.wav] [--microphone FILE.wav] [--profile]
                   [--card FILE] [--card-log] [--card-out SECONDS] [--card-in [FILE@]SECONDS]
                   [--battery PERCENT[@SECONDS]]... [--charger in|out[@SECONDS]]...
                   [--network NAME[:STRENGTH][@SECONDS]|none[@SECONDS]]... [--ring NUMBER@SECONDS]...
                   [--answer SECONDS]... [--busy SECONDS]... [--hang-up SECONDS]... [--network-log]
                   [--share FOLDER] [--internet]
                   [--text NUMBER:WORDS@SECONDS]... [--mail ADDRESS:SUBJECT:WORDS@SECONDS]... [--osmocom]
                   [--picture NUMBER:FILE[:WORDS]@SECONDS]... [--pictures FOLDER]
                   [--tune NUMBER:FILE[:WORDS]@SECONDS]... [--picture-tune NUMBER:PICTURE:TUNE[:WORDS]@SECONDS]...
                   [--sim FILE] [--no-sim] [--sim-log] [--camera PICTURE] [--camera-log] [--clock TIME|now|none]
                   [--chip-interrupt avilma|betty:BIT@SECONDS] [--load STATE] [--save STATE] [--shots PREFIX@SECONDS]...
ADDR is hexadecimal. --io logs every device access, from --after on.
--power says how long the power key is held from the start (1 second); --key taps a key (for 0.1 s): a name as listed by --keys, or a matrix number as #15.
bb5 card works on card images; --card puts one in the phone, and what the phone writes goes into the file.
--card-out and --card-in move the card while the phone runs, which it does not notice.
--share makes the files in a folder a website for the phone, at http://files/; nothing goes out to the internet.
--internet lets the phone's browser open real websites, simplified; the phone stands still while they are fetched.
--network names the made-up mobile network and gives its signal strength in percent, or switches it off.
--ring calls the phone, from no number as @SECONDS; --answer, --busy and --hang-up are what the other end of a call does.
--text sends the phone a text; those from the phone are printed at the end.
--mail sends it email, with or without a subject, from an address that can also stand for the number in the options below.
--picture sends the phone a picture message, made to fit; --pictures saves the files of those from the phone in a folder.
--tune sends it a MIDI, MP3, AMR, AAC, M4A or WAV file as it is, and --picture-tune one message with both.
--osmocom turns the phone to Osmocom's network on this computer (see osmocom/network) instead of ours.
--microphone plays a WAV file to the phone each time it records; without it, the microphone hears silence.
--camera shows the phone's camera a JPEG or PNG file; without it, the camera sees a drawn landscape.
A new phone has the computer's date and time; --clock gives another, as YYYY-MM-DD HH:MM in quotes, or none for the firmware's own.
A phone started here has a new SIM, forgotten afterwards; --sim uses and updates one in a file, --no-sim leaves the slot empty.
--save writes the whole phone at the end of the run and --load continues from it; --count still counts
from the start of the phone, not of the run. --shots writes the main display at a given time.
--profile samples the call chain every millisecond, from --after on, and counts the functions in it.
--calls logs calls to functions, from --after on, and --call-range all calls into a range; --call-memory adds what their arguments point to.";

/// The commands on card images.
fn card(args: &[String]) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let named = |path: &str| Path::new(path).file_name().map(|n| bb5_card::clean_name(&n.to_string_lossy())).unwrap_or_default();
    let (command, image, rest) = match args[..] {
        [command, image, ref rest @ ..] => (command, Path::new(image), rest),
        _ => return Err(USAGE.into()),
    };
    if command == "new" {
        let bytes = match rest {
            [] => bb5_card::DEFAULT_BYTES,
            [mb] => mb.parse::<u64>().ok().and_then(|mb| mb.checked_mul(1 << 20)).ok_or("bad size")?,
            _ => return Err(USAGE.into()),
        };
        if image.exists() {
            return Err(format!("{} exists already", image.display()));
        }
        return bb5_card::store(image, &mut bb5_card::blank(bytes)?);
    }
    let mut card = bb5_card::open(image)?;
    let text = |e: std::io::Error| e.to_string();
    match (command, rest) {
        ("list", []) => {
            for e in bb5_card::list(&mut card).map_err(text)? {
                println!("{:>12} {}{}", if e.folder { String::new() } else { e.bytes.to_string() }, e.path, if e.folder { "/" } else { "" });
            }
            let (free, all) = bb5_card::space(&mut card).map_err(text)?;
            println!("{:.1} of {:.1} MB free", free as f64 / 1048576.0, all as f64 / 1048576.0);
        }
        ("add", [from, to @ ..]) if to.len() < 2 => {
            let data = std::fs::read(from).map_err(|e| format!("{from}: {e}"))?;
            let to = to.first().map_or_else(|| bb5_card::place(&named(from)), |to| to.to_string());
            bb5_card::add(&mut card, &to, &data, bb5_card::modified(Path::new(from))).map_err(text)?;
        }
        ("get", [from, to @ ..]) if to.len() < 2 => {
            let data = bb5_card::read(&mut card, from).map_err(|e| format!("{from}: {e}"))?;
            let to = to.first().map_or_else(|| named(from), |to| to.to_string());
            std::fs::write(&to, data).map_err(|e| format!("{to}: {e}"))?;
        }
        ("remove", [name]) => bb5_card::remove(&mut card, name).map_err(|e| format!("{name}: {e}"))?,
        _ => return Err(USAGE.into()),
    }
    bb5_card::store(image, &mut card)
}

/// The commands on SIM cards.
fn sim(args: &[String]) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["new", path, ..] if Path::new(path).exists() => Err(format!("{path} exists already")),
        ["new", path] => std::fs::write(path, Sim::new().to_bytes()).map_err(|e| format!("{path}: {e}")),
        ["new", path, subscriber] => {
            let number = subscriber.parse().ok().filter(|n| *n < 10_000_000_000).ok_or("a subscriber has up to ten digits")?;
            std::fs::write(path, Sim::with_subscriber(number).to_bytes()).map_err(|e| format!("{path}: {e}"))
        }
        [command, path, ref rest @ ..] => {
            let mut sim = open_sim(path)?;
            let before = sim.fingerprint();
            match (command, rest) {
                ("list", []) => {
                    for c in sim.contacts() {
                        println!("{:>4} {:<18} {}", c.place + 1, c.name, c.number);
                    }
                }
                ("add", [name, number]) => {
                    let stored = sim.add_contact(name, number).map_err(|why| format!("{name} was not added: {why}"))?;
                    if stored.name != name.trim() {
                        println!("The name {name} is stored as {}.", stored.name);
                    }
                }
                ("remove", [place]) => {
                    let place = place.parse::<usize>().ok().and_then(|p| p.checked_sub(1));
                    if !place.is_some_and(|p| sim.remove_contact(p)) {
                        return Err("no contact has this number; bb5 sim list shows them".into());
                    }
                }
                ("import", [file]) => println!("{}", sim.import(&std::fs::read(file).map_err(|e| format!("{file}: {e}"))?)),
                ("export", [file]) => std::fs::write(file, sim.export()).map_err(|e| format!("{file}: {e}"))?,
                _ => return Err(USAGE.into()),
            }
            if sim.fingerprint() != before {
                std::fs::write(path, sim.to_bytes()).map_err(|e| format!("{path}: {e}"))?;
            }
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn open_sim(path: &str) -> Result<Sim, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    Sim::from_bytes(&bytes).map_err(|_| format!("{path} is not a SIM made by this emulator, or is damaged"))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("bb5: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Something done to the phone from outside.
enum Input {
    Pin(usize, bool),
    Key(Key, bool),
    Power(bool),
    /// Raise an interrupt in a power-management chip.
    Chip(usize, usize),
    Battery(u32),
    Charger(bool),
    Network(Settings),
    /// Call the phone from this number.
    Ring(String),
    /// Text the phone, from this number.
    Text(String, String),
    /// Email to the phone: from this address, with this subject.
    Mail(String, String, String),
    /// The same with files.
    Message(String, Vec<(String, Vec<u8>)>, String),
    /// The other end of a call does something.
    Far(fn(&mut Network, u64)),
    CardOut,
    /// Put a card in: this one, or the one taken out.
    CardIn(Option<bb5_core::soc::sd::Card>),
    /// Write the main display to a file.
    Shot(String),
    /// Start logging calls to these functions.
    Log(Vec<u32>),
}

/// A WAV file of 48 kHz stereo samples.
fn wav(samples: &[[i16; 2]]) -> Vec<u8> {
    let size = samples.len() as u32 * 4;
    let mut out = b"RIFF".to_vec();
    out.extend((size + 36).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    out.extend(48_000u32.to_le_bytes());
    out.extend(192_000u32.to_le_bytes());
    out.extend(b"\x04\0\x10\0data");
    out.extend(size.to_le_bytes());
    out.extend(samples.iter().flatten().flat_map(|s| s.to_le_bytes()));
    out
}

fn write_ppm(path: &str, panel: &Panel) -> Result<(), String> {
    let mut ppm = format!("P6 {} {} 255\n", panel.width, panel.height).into_bytes();
    ppm.extend(panel.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
    std::fs::write(path, ppm).map_err(|e| format!("{path}: {e}"))
}

/// Virtual time in cycles.
fn cycles(seconds: &str) -> Result<u64, String> {
    let s: f64 = seconds.parse().map_err(|_| format!("bad time {seconds}"))?;
    Ok((s * CPU_HZ as f64) as u64)
}

fn hex(s: &str) -> Result<u32, String> {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| format!("bad address {s}"))
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1).peekable();
    if args.next_if(|a| a == "card").is_some() {
        return card(&args.collect::<Vec<_>>());
    }
    if args.next_if(|a| a == "sim").is_some() {
        return sim(&args.collect::<Vec<_>>());
    }
    if args.peek().is_some_and(|a| a == "--keys") {
        for control in bb5_core::controls::CONTROLS {
            println!("{}", control.name);
        }
        return Ok(());
    }
    let (Some(command), Some(path)) = (args.next(), args.next()) else {
        return Err(USAGE.into());
    };
    let zip = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
    let package = Package::from_zip(&zip).map_err(|e| e.to_string())?;
    if command == "info" {
        for set in &package.sets {
            println!("version {}", set.version);
            for e in set.flash(64 << 20).and_then(|f| f.toc()).map_err(|e| e.to_string())? {
                println!("  {:08x} {:8x} {}", e.address, e.size, e.name);
            }
        }
        return Ok(());
    }
    if command != "run" {
        return Err(USAGE.into());
    }
    let (mut version, mut count, mut breaks, mut dumps) = (None, 50_000_000u64, vec![], vec![]);
    let (mut quiet, mut io, mut exceptions, mut report) = (false, false, false, false);
    let mut watches = vec![];
    let mut inputs: Vec<(u64, Input)> = vec![(0, Input::Power(true))];
    let mut power = CPU_HZ;
    let mut after = 0;
    let (mut calls, mut call_memory, mut until) = (vec![], false, None);
    let mut call_range = None;
    let (mut flash_in, mut flash_out, mut stuck, mut screens) = (None, None, None, None);
    let mut clock: Option<String> = None;
    let (mut sound, mut load, mut save, mut card) = (None, None, None, None);
    let mut heard = Vec::new();
    let (mut card_log, mut sim_log, mut no_sim, mut sim) = (false, false, false, None);
    let mut camera = None;
    let mut camera_log = false;
    let mut microphone = None;
    let mut network_log = false;
    let mut share = None;
    let mut pictures: Option<PathBuf> = None;
    let mut internet = false;
    let mut osmocom = false;
    let mut profile: Option<std::collections::HashMap<String, (u64, u64)>> = None;
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--version" => version = Some(value()?),
            "--count" => count = value()?.replace('_', "").parse().map_err(|_| "bad count")?,
            "--break" => breaks.push(hex(&value()?)?),
            "--dump" => {
                let v = value()?;
                let (at, n) = v.split_once(':').ok_or("--dump ADDR:WORDS")?;
                dumps.push((hex(at)?, n.parse::<u32>().map_err(|_| "bad word count")?));
            }
            "--after" => after = cycles(&value()?)?,
            "--call-memory" => call_memory = true,
            "--call-range" => {
                let v = value()?;
                let (low, high) = v.split_once('-').ok_or("--call-range LOW-HIGH")?;
                call_range = Some((hex(low)?, hex(high)?));
            }
            "--calls" => {
                for a in value()?.split(',') {
                    calls.push(hex(a)?);
                }
            }
            "--watch" => {
                for a in value()?.split(',') {
                    watches.push((hex(a)?, 0));
                }
            }
            "--pin" => {
                let v = value()?;
                let (change, at) = v.split_once('@').unwrap_or((&v, "0"));
                let (pin, level) = change.split_once('=').ok_or("--pin NUMBER=LEVEL[@SECONDS]")?;
                let pin = pin.parse().ok().filter(|&p| p < 96).ok_or("bad pin")?;
                inputs.push((cycles(at)?, Input::Pin(pin, level == "1")));
            }
            "--battery" => {
                let v = value()?;
                let (percent, at) = v.split_once('@').unwrap_or((&v, "0"));
                let percent = percent.parse().ok().filter(|&p| p <= 100).ok_or("--battery PERCENT[@SECONDS]")?;
                inputs.push((cycles(at)?, Input::Battery(percent)));
            }
            "--charger" => {
                let v = value()?;
                let (plug, at) = v.split_once('@').unwrap_or((&v, "0"));
                let plugged = ["out", "in"].iter().position(|&p| p == plug).ok_or("--charger in|out[@SECONDS]")?;
                inputs.push((cycles(at)?, Input::Charger(plugged == 1)));
            }
            "--chip-interrupt" => {
                let v = value()?;
                let (which, at) = v.split_once('@').ok_or("--chip-interrupt CHIP:BIT@SECONDS")?;
                let (chip, bit) = which.split_once(':').ok_or("--chip-interrupt CHIP:BIT@SECONDS")?;
                let chip = ["avilma", "betty"].iter().position(|&c| c == chip).ok_or("the chips are avilma and betty")? + 1;
                let bit = bit.parse().ok().filter(|&b| b < 16).ok_or("bad interrupt")?;
                inputs.push((cycles(at)?, Input::Chip(chip, bit)));
            }
            "--network" => {
                let v = value()?;
                let (what, at) = v.rsplit_once('@').unwrap_or((&v, "0"));
                let settings = Settings::parse(what).ok_or("--network NAME[:STRENGTH][@SECONDS]")?;
                inputs.push((cycles(at)?, Input::Network(settings)));
            }
            "--ring" => {
                let v = value()?;
                let (number, at) = v.split_once('@').ok_or("--ring NUMBER@SECONDS")?;
                inputs.push((cycles(at)?, Input::Ring(number.into())));
            }
            "--text" => {
                let v = value()?;
                let ((from, words), at) = v.rsplit_once('@').and_then(|(t, at)| Some((t.split_once(':')?, at))).ok_or("--text NUMBER:WORDS@SECONDS")?;
                inputs.push((cycles(at)?, Input::Text(from.into(), words.into())));
            }
            "--mail" => {
                let v = value()?;
                let (what, at) = v.rsplit_once('@').ok_or("--mail ADDRESS:SUBJECT:WORDS@SECONDS")?;
                let &[from, subject, words] = &what.splitn(3, ':').collect::<Vec<_>>()[..] else { return Err("--mail ADDRESS:SUBJECT:WORDS@SECONDS".into()) };
                inputs.push((cycles(at)?, Input::Mail(from.into(), subject.into(), words.into())));
            }
            "--picture" => {
                let v = value()?;
                let ((from, rest), at) = v.rsplit_once('@').and_then(|(t, at)| Some((t.split_once(':')?, at))).ok_or("--picture NUMBER:FILE[:WORDS]@SECONDS")?;
                let (file, words) = rest.split_once(':').unwrap_or((rest, ""));
                inputs.push((cycles(at)?, Input::Message(from.into(), vec![(String::new(), bb5_photo::for_message(file.as_ref())?)], words.into())));
            }
            "--tune" => {
                let v = value()?;
                let ((from, rest), at) = v.rsplit_once('@').and_then(|(t, at)| Some((t.split_once(':')?, at))).ok_or("--tune NUMBER:FILE[:WORDS]@SECONDS")?;
                let (file, words) = rest.split_once(':').unwrap_or((rest, ""));
                inputs.push((cycles(at)?, Input::Message(from.into(), vec![bb5_photo::tune_for_message(file.as_ref())?], words.into())));
            }
            "--picture-tune" => {
                let v = value()?;
                let (what, at) = v.rsplit_once('@').ok_or("--picture-tune NUMBER:PICTURE:TUNE[:WORDS]@SECONDS")?;
                let parts: Vec<&str> = what.splitn(4, ':').collect();
                let &[from, picture, tune, ..] = &parts[..] else { return Err("--picture-tune NUMBER:PICTURE:TUNE[:WORDS]@SECONDS".into()) };
                let files = vec![(String::new(), bb5_photo::for_message(picture.as_ref())?), bb5_photo::tune_for_message(tune.as_ref())?];
                inputs.push((cycles(at)?, Input::Message(from.into(), files, parts.get(3).copied().unwrap_or("").into())));
            }
            "--pictures" => pictures = Some(value()?.into()),
            "--answer" => inputs.push((cycles(&value()?)?, Input::Far(|n, _| n.answer()))),
            "--busy" => inputs.push((cycles(&value()?)?, Input::Far(Network::busy))),
            "--hang-up" => inputs.push((cycles(&value()?)?, Input::Far(Network::hang_up))),
            "--osmocom" => osmocom = true,
            "--share" => share = Some(Folder::open(value()?.as_ref())?),
            "--internet" => internet = true,
            "--network-log" => network_log = true,
            "--card-out" => inputs.push((cycles(&value()?)?, Input::CardOut)),
            "--card-in" => {
                let v = value()?;
                let (path, at) = v.split_once('@').map_or((None, &v[..]), |(path, at)| (Some(path), at));
                let other = path.map(|path| bb5_card::open(path.as_ref())).transpose()?;
                inputs.push((cycles(at)?, Input::CardIn(other)));
            }
            "--power" => power = cycles(&value()?)?,
            "--key" => {
                let v = value()?;
                let (key, at) = v.split_once('@').ok_or("--key NUMBER@SECONDS")?;
                let key = Key::parse(key).ok_or(format!("no key {key}"))?;
                let (at, held) = at.split_once(':').unwrap_or((at, "0.1"));
                let (at, held) = (cycles(at)?, cycles(held)?);
                inputs.push((at, Input::Key(key, true)));
                inputs.push((at + held, Input::Key(key, false)));
            }
            "--until-color" => until = Some(hex(&value()?)?),
            "--flash" => flash_in = Some(value()?),
            "--save-flash" => flash_out = Some(value()?),
            "--load" => load = Some(value()?),
            "--save" => save = Some(value()?),
            "--shots" => {
                let v = value()?;
                let (path, at) = v.split_once('@').ok_or("--shots PREFIX@SECONDS")?;
                inputs.push((cycles(at)?, Input::Shot(format!("{path}-main.ppm"))));
            }
            "--profile" => profile = Some(Default::default()),
            "--card-log" => card_log = true,
            "--card" => card = Some(value()?),
            "--sim" => sim = Some(value()?),
            "--no-sim" => no_sim = true,
            "--clock" => clock = Some(value()?),
            "--sim-log" => sim_log = true,
            "--camera" => camera = Some(bb5_photo::open(value()?.as_ref())?),
            "--camera-log" => camera_log = true,
            "--sound" => sound = Some(value()?),
            "--microphone" => {
                let path = value()?;
                let file = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
                microphone = Some(Clip::from_wav(&file).map_err(|e| format!("{path}: {e}"))?);
            }
            "--stuck" => stuck = Some(value()?.replace('_', "").parse::<u64>().map_err(|_| "bad count")?),
            "--screens" => screens = Some(value()?),
            "--quiet" => quiet = true,
            "--io" => io = true,
            "--exceptions" => exceptions = true,
            "--report" => report = true,
            _ => return Err(format!("unknown option {a}\n{USAGE}")),
        }
    }
    let set = package.select(version.as_deref()).ok_or("no such firmware version")?;
    let mut m = Machine::new(set.flash(64 << 20).map_err(|e| e.to_string())?.bytes);
    if let Some(path) = flash_in {
        m.soc.nor.bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    }
    // A new phone has the computer's time, unless told otherwise.
    let time = match clock.as_deref() {
        None | Some("now") => Some(bb5_core::frontend::local_time()),
        Some("none") => None,
        Some(text) => Some(bb5_core::frontend::parse_time(text).ok_or("--clock \"YYYY-MM-DD HH:MM\", now or none")?),
    };
    if let Some(time) = time.filter(|_| load.is_none()) {
        m.set_clock(time);
    }
    inputs.push((power, Input::Power(false)));
    let mut saved_cards = None;
    if let Some(path) = load {
        let then = m.load(&std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?).map_err(|e| format!("{path}: {e}"))?;
        inputs.retain(|i| i.0 >= m.soc.cycles);
        m.soc.with_network(|n, _| n.gsm.packet.net.resumed());
        saved_cards = Some(then);
    }
    if let Some(path) = &card {
        m.soc.attach_card(bb5_card::open(path.as_ref())?);
    }
    m.soc.simif.sim = match &sim {
        _ if no_sim => None,
        Some(path) => Some(open_sim(path)?),
        // A phone saved without a SIM goes on without one.
        None if saved_cards.is_some_and(|then| then[1] == 0) => None,
        None => Some(Sim::new()),
    };
    if saved_cards.is_some_and(|then| then != m.cards()) {
        eprintln!("bb5: the memory card or the SIM is not as it was when the phone was saved, which the phone does not know");
    }
    m.soc.trace.echo = !quiet;
    m.soc.verbose = io && after <= m.soc.cycles;
    m.soc.mmc.verbose = io || card_log;
    m.soc.simif.verbose = io || sim_log;
    m.soc.i2c.camera.verbose = io || camera_log;
    m.soc.show_camera(camera);
    if let Some(folder) = share {
        m.soc.dsp.network.gsm.packet.net.web.files = Some(Box::new(folder));
    }
    m.soc.dsp.network.gsm.verbose = io || network_log;
    if osmocom && inputs.iter().any(|i| matches!(i.1, Input::Message(..) | Input::Mail(..))) {
        return Err("Osmocom's network here has no packet data, which email and messages with files need".into());
    }
    #[cfg(target_os = "linux")]
    let mut osmocom = if osmocom {
        bb5_core::osmocom::attach(&mut m);
        m.soc.dsp.outside.iter_mut().for_each(|o| o.verbose = network_log);
        Some(bb5_core::osmocom::Osmocom::open().map_err(|e| format!("no way to Osmocom: {e}"))?)
    } else {
        None
    };
    #[cfg(not(target_os = "linux"))]
    if osmocom {
        return Err("Osmocom's network runs on Linux only".into());
    }
    let mut gateway = internet.then(Gateway::default);
    m.soc.dsp.network.gsm.packet.net.web.online = internet;
    m.log_exceptions = exceptions;
    m.breakpoints = breaks;
    inputs.push((after, Input::Log(calls)));
    m.call_memory = call_memory;
    m.watches = watches;

    let start = std::time::Instant::now();
    let already = m.cpu.instructions;
    // In slices, so that polling an unmodelled register can end the run early.
    let mut left = count.saturating_sub(m.soc.cycles);
    inputs.sort_by_key(|i| i.0);
    let mut inputs = inputs.into_iter().peekable();
    let mut pulled = None;
    let stop = loop {
        while let Some((_, input)) = inputs.next_if(|i| i.0 <= m.soc.cycles) {
            match input {
                Input::Pin(pin, level) => m.soc.set_pin(pin, level),
                Input::Chip(chip, bit) => m.soc.raise_chip_interrupt(chip, bit),
                Input::Battery(percent) => m.soc.cbus.battery.set_percent(percent),
                Input::Charger(plugged) => m.soc.set_charger(plugged),
                Input::Network(settings) => m.soc.with_network(|n, _| n.set(settings)),
                Input::Ring(number) => m.soc.with_network(|n, now| n.ring(&number, now)),
                Input::Text(from, words) => {
                    m.soc.with_network(|n, now| n.text(&from, &words, time.unwrap_or(0) + (now / CPU_HZ) as i64))?;
                }
                Input::Message(from, files, words) => {
                    m.soc.with_network(|n, now| n.message(&from, &words, files, time.unwrap_or(0) + (now / CPU_HZ) as i64))?;
                }
                Input::Mail(from, subject, words) => {
                    m.soc.with_network(|n, now| n.mail(&from, &subject, &words, Vec::new(), time.unwrap_or(0) + (now / CPU_HZ) as i64))?;
                }
                Input::Far(act) => m.soc.with_network(act),
                Input::CardOut => pulled = m.soc.insert_card(None).or(pulled),
                Input::CardIn(other) => {
                    if let Some(card) = other.or(pulled.take()) {
                        m.soc.insert_card(Some(card));
                    }
                }
                Input::Key(key, down) => key.set(&mut m, down),
                Input::Log(calls) => {
                    m.calls = calls;
                    m.call_range = call_range;
                    m.soc.verbose = io;
                }
                Input::Shot(path) => write_ppm(&path, &m.soc.lcd.panels[0])?,
                Input::Power(down) => {
                    Key::Power.set(&mut m, down);
                }
            }
        }
        let to_input = inputs.peek().map_or(u64::MAX, |i| i.0 - m.soc.cycles);
        // Off a round number, to not run in step with the firmware's own timers.
        let resolution = if profile.is_some() && m.soc.cycles >= after { 96_137 } else { u64::MAX };
        let slice = left.min(resolution).min(to_input).min(if until.is_some() { 1000 } else { 10_000_000 }).min(if gateway.is_some() { CPU_HZ / 100 } else { u64::MAX }).min(if microphone.is_some() { CPU_HZ / 100 } else { u64::MAX });
        #[cfg(target_os = "linux")]
        let slice = match &mut osmocom {
            Some(osmocom) => {
                let leash = osmocom.exchange(&mut m);
                if leash == Some(0) {
                    osmocom.wait();
                    continue;
                }
                slice.min(leash.unwrap_or(u64::MAX)).min(CPU_HZ / 1000)
            }
            None => slice,
        };
        let changes = m.soc.lcd.panels[0].changes;
        let before: std::collections::BTreeMap<u32, u64> = m.soc.unmodelled.iter().map(|(a, t)| (*a, t.reads)).collect();
        let stop = m.run(slice);
        if let Some(clip) = &mut microphone {
            clip.play(&mut m.soc);
        }
        if let Some(gateway) = &mut gateway {
            let mut come = gateway.exchange(&mut m.soc.dsp.network.gsm.packet.net.web);
            come.extend(std::iter::from_fn(|| gateway.wait()));
            come.into_iter().for_each(|(id, answer)| m.soc.with_network(|n, _| n.gsm.packet.net.web.answer(id, answer)));
        }
        if sound.is_some() {
            heard.extend(m.soc.take_sound());
        }
        left -= slice;
        if let Some(counts) = profile.as_mut().filter(|_| resolution != u64::MAX) {
            let mut chain = if m.cpu.halted { vec!["idle".to_string()] } else { m.callers() };
            let here = chain[0].clone();
            chain.sort();
            chain.dedup();
            for at in chain {
                let count = counts.entry(at.clone()).or_default();
                count.0 += 1;
                count.1 += (at == here) as u64;
            }
        }
        let polled = m.soc.unmodelled.iter().find(|(a, t)| stuck.is_some_and(|n| t.reads - before.get(a).unwrap_or(&0) > n));
        if let Some((a, _)) = polled {
            println!("polling unmodelled register {a:08x}");
        }
        let drawn = m.soc.lcd.panels[0].changes != changes && until.is_some_and(|c| m.soc.lcd.panels[0].pixels.contains(&c));
        let on = stop == Stop::Budget || stop == Stop::PowerOff && inputs.peek().is_some();
        if drawn || !on || left == 0 || polled.is_some() {
            break stop;
        }
    };
    if let Some(prefix) = screens {
        for (name, panel) in [("main", &m.soc.lcd.panels[0]), ("outer", &m.soc.lcd.panels[1])] {
            println!("{name} display: visible {}, {} changes, unknown commands {:x?}", panel.visible(), panel.changes, panel.unknown);
            write_ppm(&format!("{prefix}-{name}.ppm"), panel)?;
        }
    }
    if let (Some(path), Some(card)) = (&card, m.soc.mmc.card.as_mut().or(pulled.as_mut())) {
        bb5_card::store(path.as_ref(), card)?;
    }
    if let (Some(path), Some(sim)) = (&sim, &m.soc.simif.sim) {
        std::fs::write(path, sim.to_bytes()).map_err(|e| format!("{path}: {e}"))?;
    }
    if let Some(path) = save {
        std::fs::write(&path, m.save()).map_err(|e| format!("{path}: {e}"))?;
    }
    if let Some(path) = flash_out {
        std::fs::write(path, &m.soc.nor.bytes).map_err(|e| e.to_string())?;
    }
    // As good as known, for those from the phone.
    m.soc.dsp.network.set_time(time.unwrap_or(0) + (m.soc.cycles / CPU_HZ) as i64);
    for text in m.soc.dsp.network.texts() {
        println!("text {} {}{}: {}", if text.sent { "to" } else { "from" }, text.who, match text.fate {
            Fate::Waiting => " (waiting)",
            Fate::Lost => " (not delivered)",
            Fate::Delivered => "",
        }, text.words);
        for file in &text.files {
            println!("  with {} ({}, {} bytes)", file.name, file.kind, file.data.len());
        }
        if let Some(folder) = pictures.as_ref().filter(|_| text.sent) {
            bb5_photo::store(folder, text)?.iter().for_each(|path| println!("  saved as {}", path.display()));
        }
    }
    let seconds = start.elapsed().as_secs_f64();
    let n = m.cpu.instructions;
    println!("stopped: {stop:x?} after {n} instructions ({:.0} MIPS)", (n - already) as f64 / seconds / 1e6);
    println!("fingerprint {:016x}", m.fingerprint());
    for row in 0..4 {
        println!("{}", (0..4).map(|i| format!("r{:<2} {:08x}  ", row * 4 + i, m.cpu.r[row * 4 + i])).collect::<String>());
    }
    println!("pc  {:08x}  cpsr {:08x}  mmu {}", m.cpu.pc, m.cpu.cpsr(), if m.cpu.mmu.enabled() { "on" } else { "off" });
    if stop != Stop::Budget || report {
        let b: Vec<_> = m.branches().iter().rev().take(16).map(|(f, t)| format!("{f:x}>{t:x}")).collect();
        println!("recent branches, newest first: {}", b.join(" "));
    }
    if stop != Stop::Budget || report {
        println!("likely callers, innermost first: {}", m.callers().join(" "));
    }
    for (at, words) in dumps {
        println!("{at:08x} is physical {:08x?}", m.cpu.physical(&mut m.soc, at));
        for i in 0..words {
            let a = at + i * 4;
            if i % 8 == 0 {
                print!("{}{a:08x}:", if i > 0 { "\n" } else { "" });
            }
            match m.cpu.peek32(&mut m.soc, a) {
                Some(v) => print!(" {v:08x}"),
                None => print!(" --------"),
            }
        }
        println!();
    }
    if let Some(counts) = profile {
        let mut counts: Vec<_> = counts.into_iter().collect();
        counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        println!("samples with this return address on the stack, and in the link register:");
        for (at, (any, top)) in counts.iter().take(100) {
            println!("  {at} {any} {top}");
        }
    }
    if let Some(path) = sound {
        std::fs::write(&path, wav(&heard)).map_err(|e| format!("{path}: {e}"))?;
    }
    if report {
        println!("replaced behaviour: {:?}", m.hle.used);
        println!("secure services: {:x?}", m.hle.services);
        println!("protected applications: {:x?}", m.hle.applications);
        for (at, from_mcu, bytes) in &m.soc.dsp.log {
            println!("  {:8.3} s {} {bytes:02x?}", *at as f64 / bb5_core::soc::timer::CPU_HZ as f64, if *from_mcu { "to DSP  " } else { "from DSP" });
        }
        println!("I2C addresses without a device: {:x?}", m.soc.i2c.probed);
        println!("interrupts taken: {:x?}", m.soc.intc.taken.iter().enumerate().filter(|(_, n)| **n > 0).collect::<Vec<_>>());
        println!("interrupts enabled {:x?}, blocked {:x?}, gate {:x?}", m.soc.intc.enabled(), m.soc.intc.blocked(), m.soc.intc.read(0x90));
        println!("unmodelled registers:");
        for (a, t) in &m.soc.unmodelled {
            println!("  {a:08x} reads {:<8} writes {:<6} last write {:08x} pc {:08x}..{:08x}", t.reads, t.writes, t.last_write, t.first_pc, t.last_pc);
        }
        let c: Vec<_> = m.soc.cbus.touched.iter().map(|((s, r), n)| format!("{s}:{r:02x} r{} w{} ={:04x}", n[0], n[1], m.soc.cbus.chip[*s as usize][*r as usize])).collect();
        println!("CBUS: {}", c.join(", "));
        println!("unknown flash commands: {:x?}", m.soc.nor.unknown);
    }
    Ok(())
}


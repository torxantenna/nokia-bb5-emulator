//! The emulator in a window of its own.

mod picture;
#[cfg(feature = "sound")]
mod sound;
#[cfg(not(feature = "sound"))]
mod sound {
    /// Stands in when built without sound.
    pub struct Sound;
    impl Sound {
        pub fn open() -> Result<Sound, String> {
            Err("built without sound".into())
        }
        pub fn push(&self, _: &[[i16; 2]]) {}
    }
    pub struct Microphone;
    impl Microphone {
        pub fn open() -> Result<Microphone, String> {
            Err("built without sound".into())
        }
        pub fn take(&mut self) -> Vec<i16> {
            Vec::new()
        }
    }
}
mod terminal;
#[cfg(not(target_os = "linux"))]
mod osmocom {
    /// Stands in where there is no way to Osmocom's network.
    pub struct Osmocom;
    impl Osmocom {
        pub fn open() -> std::io::Result<Osmocom> {
            Err(std::io::Error::other("it runs on Linux only"))
        }
        pub fn exchange(&mut self, _: &mut bb5_core::Machine) -> Option<u64> {
            None
        }
    }
    pub fn attach(_: &mut bb5_core::Machine) {}
}
#[cfg(not(target_os = "linux"))]
use osmocom::{attach, Osmocom};

use bb5_core::controls::{Key, CONTROLS};
use bb5_core::frontend::{describe, local_time, restart_with, resume, switch_on, Line, Pace, Slots};
#[cfg(target_os = "linux")]
use bb5_core::osmocom::{attach, Osmocom};
use bb5_core::net::files::Folder;
use bb5_core::microphone::Clip;
use bb5_core::network::Settings;
use bb5_core::sim::Sim;
use bb5_core::soc::sd::Card;
use bb5_core::{Machine, Stop};
use bb5_fw::Package;
use bb5_gateway::Gateway;
use picture::{Picture, HEIGHT, WIDTH};
use std::fs::File;
use std::io::Write;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key as Pressed, NamedKey, PhysicalKey};
use winit::window::{Window, WindowId};

const USAGE: &str = "usage: bb5-desktop [FIRMWARE.zip] [--new] [--card FILE] [--sim FILE | --no-sim]
                   [--camera PICTURE] [--microphone FILE.wav] 
                   [--network NAME[:STRENGTH] | --network none] [--caller NUMBER]
                   [--share FOLDER] [--internet] [--pictures FOLDER]
                   [--phone NAME] [--osmocom]

Without a firmware file, drop one on the window. The phone is saved next to it as FIRMWARE.phone
when the window closes, and continues from there. --new ignores a saved phone and replaces it.

Drop other files on the window to put them on the phone's memory card; the phone then starts again.
The card is FIRMWARE.card, next to the firmware, or the card image given with --card.

A new phone has a made-up SIM card, kept as FIRMWARE.sim or in the file given with --sim. Drop a
contacts file (.vcf) on the window to put its contacts there. Without the window open, bb5 sim lists
and changes them. The SIM's PIN is 0000, and not asked for.

The phone's camera sees a drawn landscape, or the JPEG or PNG file given with --camera. Press Ctrl+K
and drop a picture on the window to show it another; Ctrl+K again brings the landscape back.

The phone's microphone hears silence. Ctrl+U lets it hear the computer's microphone, which is in use only
while the phone records, and again nothing. With --microphone it hears a WAV file, from its start at each
recording.

The phone has a made-up network, named Emulator until --network names it otherwise, with a signal
strength in percent, or takes it away. The window's title shows calls. When you call from the phone,
Ctrl+A answers at the other end, Ctrl+B is busy there and Ctrl+H hangs up. Ctrl+L calls the phone, from
the number given with --caller or else from a withheld one. No call ever leaves the emulator.

Texts from the phone appear in the terminal this was started from. To text the phone, type there:
text 5551234 Words, or with a name in quotes: text \"My Bank\" Words. For a picture message, type:
picture 5551234 photo.jpg Words. For a tune, type tune 5551234 song.mp3 Words, and for both in one
message, card 5551234 photo.jpg song.mp3 Words. Files from the phone are saved in the folder given with
--pictures. Without it, the terminal says how to save them.

The phone's WEB key opens a start page. With --share, the files in a folder are a website there, at
http://files/: an index.html if there is one, or else a list.

--internet lets the phone open real websites, simplified for it, and Ctrl+W switches that on and off. The
phone then really goes online from this computer. Its pages pass through this program unencrypted, with
everything you type into them, so passwords do not belong there. Your home network stays out of reach.

--phone gives the phone a name, for several phones with the same firmware. Each has a window, a SIM card
with a subscriber number of its own, and files of its own: FIRMWARE.NAME.phone, .sim and .card.

--osmocom turns the phone to Osmocom's network on this computer, which osmocom/network starts, instead
of the made-up one (Linux only). Phones there can call and text each other. Nothing is transmitted.

Keys: digits * # | arrows, Enter | Q and E soft keys | S send, Esc end (hold: off or on)
      Page up and down: volume | F fold | Ctrl+R restart | Ctrl+M sound off or on
      Ctrl+I SIM card out or in | Ctrl+P charger in or out | Ctrl+up, down: battery fuller, emptier
      Ctrl+K picture for the camera | Ctrl+U microphone on or off | Ctrl+N network off or on
      Ctrl+W real websites on or off
      Ctrl+L call the phone | Ctrl+A answer, Ctrl+B busy, Ctrl+H hang up at the other end";

const BUSY: &str = "There is a call already.";
const ONLINE: &str = "The phone can open real websites now. Do not type passwords there.";
const NO_OSMOCOM: &str = "Osmocom's network does not run; osmocom/network start starts it.";

/// The firmware's key for a key on the keyboard.
fn control(key: &Pressed) -> Option<&'static str> {
    Some(match key {
        Pressed::Named(NamedKey::ArrowUp) => "up",
        Pressed::Named(NamedKey::ArrowDown) => "down",
        Pressed::Named(NamedKey::ArrowLeft) => "left",
        Pressed::Named(NamedKey::ArrowRight) => "right",
        Pressed::Named(NamedKey::Enter) => "select",
        Pressed::Named(NamedKey::Escape) => "end",
        Pressed::Named(NamedKey::PageUp) => "volume-up",
        Pressed::Named(NamedKey::PageDown) => "volume-down",
        Pressed::Character(c) => match c.to_lowercase().as_str() {
            "*" => "star",
            "#" => "hash",
            "q" => "left-soft",
            "e" => "right-soft",
            "s" => "send",
            "f" => "fold",
            digit => CONTROLS.iter().find(|c| c.name.len() == 1 && c.name == digit)?.name,
        },
        _ => return None,
    })
}

/// What the command line says about the phone's cards.
#[derive(Default)]
struct Wishes {
    card: Option<PathBuf>,
    sim: Option<PathBuf>,
    no_sim: bool,
    camera: Option<PathBuf>,
    microphone: Option<PathBuf>,
    network: Option<Settings>,
    osmocom: bool,
    /// The folder that the phone sees as a website.
    share: Option<PathBuf>,
    /// The phone may open real websites.
    internet: bool,
    /// The phone's name, for one of several.
    name: Option<String>,
}

/// Whether a phone can have this name, which becomes part of the names of its files.
fn fit(name: &str) -> bool {
    !name.is_empty() && name.len() <= 40 && name != "unreadable" && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

/// The file of this kind that belongs to a phone, next to the firmware.
fn own_file(firmware: &Path, name: Option<&str>, kind: &str) -> PathBuf {
    firmware.with_extension(name.map_or(kind.into(), |name| format!("{name}.{kind}")))
}

/// A new SIM card. A phone with a name gets a subscriber number of its own, by chance.
fn new_sim(name: Option<&str>) -> Sim {
    use std::hash::{BuildHasher, RandomState};
    match name {
        Some(name) => Sim::with_subscriber(RandomState::new().hash_one(name)),
        None => Sim::new(),
    }
}

struct Phone {
    name: Option<String>,
    /// Where it is saved.
    file: PathBuf,
    /// Held while a phone with a name is open, so that no other window writes its files.
    _lock: Option<File>,
    osmocom: Option<Osmocom>,
    /// The way to real websites, once it was used.
    gateway: Option<Gateway>,
    /// Where the memory card is kept; there may be none yet.
    card: PathBuf,
    sim: PathBuf,
    /// The SIM card while it is not in the phone.
    spare: Option<Sim>,
    machine: Machine,
    pace: Pace,
    crashed: bool,
}

impl Phone {
    fn open(firmware: &Path, new: bool, wishes: Wishes) -> Result<(Phone, String), String> {
        let name = wishes.name.as_deref();
        let file = own_file(firmware, name, "phone");
        let lock = name.map(|name| lock(&own_file(firmware, Some(name), "lock"), name)).transpose()?;
        let osmocom = wishes.osmocom.then(Osmocom::open).transpose().map_err(|e| format!("No way to Osmocom's network: {e}"))?;
        let zip = std::fs::read(firmware).map_err(|e| format!("{}: {e}", firmware.display()))?;
        let package = Package::from_zip(&zip).map_err(|e| e.to_string())?;
        let set = package.select(None).ok_or("this file holds no complete firmware")?;
        let flash = set.flash(64 << 20).map_err(|e| e.to_string())?;
        // A card that cannot be read is an error, so that nothing ever writes over it.
        let own = own_file(firmware, name, "card");
        let card = if wishes.card.is_some() || own.exists() { Some(bb5_card::open(wishes.card.as_ref().unwrap_or(&own))?) } else { None };
        let own_sim = own_file(firmware, name, "sim");
        let sim = if wishes.sim.is_some() || own_sim.exists() { Some(open_sim(wishes.sim.as_ref().unwrap_or(&own_sim))?) } else { None };
        let mut slots = Slots { card, sim };
        let mut spare = if wishes.no_sim { slots.sim.take() } else { None };
        let mut note = String::new();
        let mut machine = Machine::new(flash.bytes.clone());
        let saved = std::fs::read(&file).ok().filter(|_| !new);
        let mut continued = false;
        if let Some(saved) = saved {
            match resume(&mut machine, &saved, &mut slots) {
                Ok(how) => {
                    continued = true;
                    note = how.note().into();
                    // Left out by a phone saved without a SIM.
                    if let Some(sim) = slots.sim.take() {
                        if wishes.sim.is_some() {
                            let slots = Slots { sim: Some(sim), ..Slots::take(&mut machine) };
                            restart_with(&mut machine, slots);
                        } else {
                            spare = Some(sim);
                        }
                    }
                }
                Err(e) => {
                    // Keep what could not be read; closing the window would replace it.
                    let aside = file.with_extension("unreadable.phone");
                    std::fs::rename(&file, &aside).map_err(|e| e.to_string())?;
                    note = format!("Saved phone not used ({e}); it is now {}", aside.display());
                    machine = Machine::new(flash.bytes);
                }
            }
        }
        if !continued {
            if slots.sim.is_none() && !wishes.no_sim {
                slots.sim = Some(new_sim(name));
            }
            slots.fit(&mut machine);
            // Has no effect on a phone that has stored anything.
            machine.set_clock(local_time());
            switch_on(&mut machine);
        }
        if let Some(settings) = wishes.network {
            machine.soc.with_network(|n, _| n.set(settings));
        }
        if let Some(folder) = &wishes.share {
            machine.soc.dsp.network.gsm.packet.net.web.files = Some(Box::new(Folder::open(folder)?));
        }
        if osmocom.is_some() {
            attach(&mut machine);
        }
        let (card, sim) = (wishes.card.unwrap_or(own), wishes.sim.unwrap_or(own_sim));
        let mut phone = Phone { name: wishes.name, file, _lock: lock, osmocom, card, sim, spare, machine, pace: Pace::default(), crashed: false, gateway: None };
        if wishes.internet {
            phone.go_online(true);
        }
        Ok((phone, note))
    }

    fn online(&self) -> bool {
        self.machine.soc.dsp.network.gsm.packet.net.web.online
    }

    fn go_online(&mut self, on: bool) {
        self.machine.soc.dsp.network.gsm.packet.net.web.online = on;
        if on {
            self.gateway.get_or_insert_default();
        }
    }

    /// Take the phone's requests to the internet, and give it the answers that have come.
    fn fetch(&mut self) {
        let Some(gateway) = &mut self.gateway else { return };
        for (id, answer) in gateway.exchange(&mut self.machine.soc.dsp.network.gsm.packet.net.web) {
            self.machine.soc.with_network(|n, _| n.gsm.packet.net.web.answer(id, answer));
        }
    }

    fn restart(&mut self) {
        self.machine.power_on();
        switch_on(&mut self.machine);
        self.crashed = false;
    }

    /// End a call through Osmocom's network before the phone goes. That network does not notice when a
    /// phone is gone, and would leave the other one in the call.
    fn hang_up(&mut self) {
        let Some(osmocom) = self.osmocom.as_mut().filter(|_| !self.crashed && self.machine.soc.dsp.speaking()) else { return };
        let (began, end) = (Instant::now(), Key::parse("end").expect("a key"));
        let now = || began.elapsed().as_secs_f64() * 1000.0;
        end.set(&mut self.machine, true);
        while self.machine.soc.dsp.speaking() && now() < 3000.0 {
            if now() > 150.0 {
                end.set(&mut self.machine, false);
            }
            if self.pace.run_with(&mut self.machine, 5.0, now, |m| osmocom.exchange(m)) != Stop::Budget {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        end.set(&mut self.machine, false);
    }

    /// Take the SIM card out, or put it in. Returns what to tell the user.
    fn move_sim(&mut self) -> String {
        let mut slots = Slots::take(&mut self.machine);
        let out = slots.sim.is_some();
        if out {
            self.spare = slots.sim.take();
        } else {
            slots.sim = Some(self.spare.take().unwrap_or_else(|| new_sim(self.name.as_deref())));
        }
        restart_with(&mut self.machine, slots);
        self.crashed = false;
        format!("The SIM card is {}. The phone starts again.", if out { "out" } else { "in" })
    }

    /// Put contacts files on the SIM card and other files on the memory card, and start the phone
    /// again. Returns what to tell the user.
    fn add(&mut self, files: &[PathBuf]) -> Result<String, String> {
        let (contacts, files): (Vec<_>, Vec<_>) =
            files.iter().cloned().partition(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("vcf") || e.eq_ignore_ascii_case("vcard")));
        let mut slots = Slots::take(&mut self.machine);
        let mut said = Vec::new();
        for file in &contacts {
            let sim = slots.sim.get_or_insert_with(|| self.spare.take().unwrap_or_else(|| new_sim(self.name.as_deref())));
            said.push(match std::fs::read(file) {
                Ok(bytes) => sim.import(&bytes).to_string(),
                Err(e) => format!("{}: {e}", file.display()),
            });
        }
        let mut result = Ok(());
        if !files.is_empty() {
            match self.add_files(&mut slots.card, &files) {
                Ok(text) => said.push(text),
                Err(e) => result = Err(e),
            }
        }
        restart_with(&mut self.machine, slots);
        self.crashed = false;
        result?;
        Ok(format!("{} The phone starts again.", said.join(" ")))
    }

    fn add_files(&mut self, slot: &mut Option<Card>, files: &[PathBuf]) -> Result<String, String> {
        if slot.is_none() {
            *slot = Some(bb5_card::blank(bb5_card::DEFAULT_BYTES)?);
        }
        let card = slot.as_mut().unwrap();
        let mut problem = String::new();
        let mut count = 0;
        for file in files {
            match copy(card, file) {
                Ok(()) => count += 1,
                Err(e) => problem = format!(" Not added: {}: {e}.", file.display()),
            }
        }
        bb5_card::store(&self.card, card)?;
        Ok(format!("{count} {} added to the memory card.{problem}", if count == 1 { "file" } else { "files" }))
    }

    fn save(&mut self) -> Result<(), String> {
        // Going back to a crashed phone would be no use.
        if self.crashed {
            return Ok(());
        }
        if let Some(card) = &mut self.machine.soc.mmc.card {
            bb5_card::store(&self.card, card)?;
        }
        if let Some(sim) = self.machine.soc.simif.sim.as_ref().or(self.spare.as_ref()) {
            replace(&self.sim, &sim.to_bytes())?;
        }
        replace(&self.file, &self.machine.save())
    }
}

/// Make sure that this window is the only one with the phone of this name, for as long as the result is kept.
fn lock(path: &Path, name: &str) -> Result<File, String> {
    let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(format!("The phone {name} is open in another window.")),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("{}: {e}", path.display())),
    }
}

/// Written aside first, so that a full disk cannot spoil the old one.
fn replace(to: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, to)).map_err(|e| format!("{}: {e}", to.display()))
}

fn open_sim(path: &Path) -> Result<Sim, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Sim::from_bytes(&bytes).map_err(|_| format!("{} is not a SIM made by this emulator, or is damaged", path.display()))
}

fn copy(card: &mut Card, file: &Path) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    if std::fs::metadata(file).map_err(text)?.len() > card.bytes() {
        return Err("larger than the card".into());
    }
    let data = std::fs::read(file).map_err(text)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    bb5_card::add(card, &bb5_card::place(&name), &data, bb5_card::modified(file)).map_err(text)
}

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

/// What the phone's microphone hears.
enum Hearing {
    Nothing,
    File(Clip),
    /// The computer's microphone, open while the phone listens.
    Computer(Option<sound::Microphone>),
}

struct App {
    open: Option<PathBuf>,
    new: bool,
    wishes: Wishes,
    /// The next file dropped is for the camera to see.
    showing: bool,
    /// Files dropped on the window, which arrive one at a time.
    dropped: Vec<PathBuf>,
    phone: Option<Phone>,
    window: Option<(Rc<Window>, Surface)>,
    picture: Picture,
    message: String,
    /// The window's title.
    title: String,
    /// Lines typed in the terminal, and what it was told about texts.
    terminal: Receiver<String>,
    /// Where pictures from the phone go.
    pictures: Option<PathBuf>,
    teller: terminal::Teller,
    /// Whom the phone sent a text, until the next key.
    texted: Option<String>,
    /// Who Ctrl+L calls from.
    caller: String,
    /// Keys held on the keyboard, and the one under the mouse.
    held: Vec<&'static str>,
    /// The keys on the keyboard that hold them.
    places: Vec<(PhysicalKey, &'static str)>,
    clicked: Option<&'static str>,
    mouse: (f64, f64),
    ctrl: bool,
    sound: Option<sound::Sound>,
    hearing: Hearing,
    began: Instant,
}

impl App {
    fn open(&mut self, firmware: &Path, new: bool) {
        self.close();
        let camera = self.wishes.camera.take();
        let microphone = self.wishes.microphone.take();
        // The cards were for the first firmware only.
        let next = Wishes { osmocom: self.wishes.osmocom, share: self.wishes.share.clone(), internet: self.wishes.internet, name: self.wishes.name.clone(), ..Default::default() };
        match Phone::open(firmware, new, std::mem::replace(&mut self.wishes, next)) {
            Ok((phone, note)) => {
                self.teller = terminal::Teller::new(&phone.machine.soc.dsp.network);
                self.phone = Some(phone);
                self.message = note;
                if let Some(picture) = camera {
                    self.show(&picture);
                }
                if let Some(file) = microphone {
                    let clip = std::fs::read(&file).map_err(|e| e.to_string()).and_then(|f| Clip::from_wav(&f).map_err(String::from));
                    match clip {
                        Ok(clip) => self.hearing = Hearing::File(clip),
                        Err(e) => self.message = format!("{}: {e}", file.display()),
                    }
                }
            }
            Err(e) => self.message = e,
        }
    }

    fn close(&mut self) {
        if let Some(phone) = &mut self.phone {
            phone.hang_up();
        }
        if let Some(Err(e)) = self.phone.take().map(|mut p| p.save()) {
            eprintln!("bb5-desktop: the phone was not saved: {e}");
        }
    }

    fn show(&mut self, file: &Path) {
        let Some(phone) = &mut self.phone else { return };
        self.message = match bb5_photo::open(file) {
            Ok(picture) => {
                phone.machine.soc.show_camera(Some(picture));
                format!("The camera sees {}.", file.file_name().unwrap_or_default().to_string_lossy())
            }
            Err(e) => e,
        };
    }

    /// Let the phone hear, now that it has run a little.
    fn hear(&mut self) {
        let Some(phone) = &mut self.phone else { return };
        let soc = &mut phone.machine.soc;
        match &mut self.hearing {
            Hearing::Nothing => {}
            Hearing::File(clip) => clip.play(soc),
            Hearing::Computer(open) if soc.recording() => {
                if open.is_none() {
                    match sound::Microphone::open() {
                        Ok(microphone) => *open = Some(microphone),
                        Err(e) => {
                            self.message = format!("No microphone: {e}.");
                            self.hearing = Hearing::Nothing;
                            return;
                        }
                    }
                }
                if let Some(microphone) = open {
                    soc.hear(&microphone.take());
                }
            }
            Hearing::Computer(open) => *open = None,
        }
    }

    /// A zip is firmware; anything else goes on the cards, once there is a phone.
    fn take_dropped(&mut self) {
        let files = std::mem::take(&mut self.dropped);
        if std::mem::take(&mut self.showing) && self.phone.is_some() {
            return self.show(&files[0]);
        }
        let zip = files.iter().find(|f| self.phone.is_none() || f.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")));
        if let Some(zip) = zip {
            return self.open(zip, false);
        }
        self.release_all();
        if let Some(phone) = &mut self.phone {
            self.message = phone.add(&files).unwrap_or_else(|e| e);
        }
    }

    fn press(&mut self, name: &'static str, down: bool) {
        if let (Some(phone), Some(key)) = (&mut self.phone, Key::parse(name)) {
            key.set(&mut phone.machine, down);
        }
    }

    /// A key let go is known by its place: with Shift let go first, * comes back as 8.
    fn typed(&mut self, place: PhysicalKey, name: Option<&'static str>, down: bool) {
        let name = if down {
            self.places.retain(|&(p, _)| p != place);
            self.places.extend(name.map(|name| (place, name)));
            name
        } else {
            self.places.iter().position(|&(p, _)| p == place).map(|i| self.places.remove(i).1)
        };
        if let Some(name) = name {
            self.key(name, down);
        }
    }

    fn key(&mut self, name: &'static str, down: bool) {
        if self.held.contains(&name) != down {
            self.held.retain(|&h| h != name);
            if down {
                self.held.push(name);
            }
            self.press(name, down);
        }
    }

    /// What Ctrl and this key do to the network. Returns whether it is one of its keys.
    fn network(&mut self, key: &Pressed) -> bool {
        let Pressed::Character(key) = key else { return false };
        if !["n", "l", "a", "b", "h"].contains(&key.as_str()) {
            return false;
        }
        let Some(phone) = &mut self.phone else { return true };
        if phone.osmocom.is_some() && key != "n" {
            self.message = terminal::OSMOCOM.into();
            return true;
        }
        let line = Line::of(&phone.machine);
        let caller = self.caller.clone();
        phone.machine.soc.with_network(|n, now| match key.as_str() {
            "n" => {
                let settings = n.settings().clone();
                n.set(Settings { on: !settings.on, ..settings });
            }
            "l" if line.ring => n.ring(&caller, now),
            "a" => n.answer(),
            "b" => n.busy(now),
            "h" => n.hang_up(now),
            _ => {}
        });
        self.message = match key.as_str() {
            "n" if phone.machine.soc.dsp.network.settings().on => "The phone has a network.".into(),
            "n" => "The phone has no network.".into(),
            "l" if !line.ring && line.hang_up => BUSY.into(),
            "l" if !line.ring => line.text,
            _ => String::new(),
        };
        true
    }

    /// Texts between the terminal and the phone.
    fn texts(&mut self) {
        let mut said = Vec::new();
        for line in self.terminal.try_iter() {
            let Some(phone) = &mut self.phone else {
                said.push(terminal::act(&line, None, false));
                continue;
            };
            let osmocom = phone.osmocom.is_some();
            said.push(phone.machine.soc.with_network(|n, _| terminal::act(&line, Some(n), osmocom)));
        }
        if let Some(phone) = &mut self.phone {
            let (news, to) = self.teller.tell(&mut phone.machine.soc.dsp.network, self.pictures.as_deref());
            said.extend(news);
            self.texted = to.or(self.texted.take());
        }
        let mut out = std::io::stdout();
        for line in said.iter().filter(|l| !l.is_empty()) {
            // Nobody may be listening, which is no reason to stop.
            let _ = writeln!(out, "{line}");
        }
    }

    fn click(&mut self, down: bool) {
        if let Some(name) = self.clicked.take() {
            self.press(name, false);
        }
        if let (true, Some((window, _))) = (down, &self.window) {
            let size = window.inner_size();
            self.clicked = picture::hit(self.mouse, (size.width, size.height));
            if let Some(name) = self.clicked {
                self.press(name, true);
            }
        }
    }

    fn release_all(&mut self) {
        self.click(false);
        for name in std::mem::take(&mut self.held) {
            self.press(name, false);
        }
    }

    fn draw(&mut self) -> Result<(), softbuffer::SoftBufferError> {
        let Some((window, surface)) = &mut self.window else { return Ok(()) };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return Ok(()) };
        surface.resize(w, h)?;
        let mut buffer = surface.buffer_mut()?;
        self.picture.show(&mut buffer, (size.width, size.height));
        buffer.present()
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        let size = LogicalSize::new(WIDTH as f64 * 1.5, HEIGHT as f64 * 1.5);
        let attributes = Window::default_attributes().with_title("Nokia 6555").with_inner_size(size);
        let made = events.create_window(attributes).map_err(|e| e.to_string()).and_then(|w| {
            let window = Rc::new(w);
            let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
            let surface = Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
            Ok((window, surface))
        });
        match made {
            Ok(window) => self.window = Some(window),
            Err(e) => {
                eprintln!("bb5-desktop: no window: {e}");
                events.exit();
            }
        }
        if let Some(firmware) = self.open.take() {
            let new = self.new;
            self.open(&firmware, new);
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::DroppedFile(file) => self.dropped.push(file),
            WindowEvent::ModifiersChanged(m) => self.ctrl = m.state().control_key(),
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                if down {
                    self.texted = None;
                }
                if self.ctrl && down && event.logical_key == Pressed::Character("m".into()) {
                    if !event.repeat {
                        self.sound = if self.sound.is_some() { None } else { open_sound() };
                    }
                } else if self.ctrl && down && event.logical_key == Pressed::Character("i".into()) {
                    if !event.repeat {
                        self.release_all();
                        if let Some(phone) = &mut self.phone {
                            self.message = phone.move_sim();
                        }
                    }
                } else if self.ctrl && down && event.logical_key == Pressed::Character("k".into()) {
                    if let (Some(phone), false) = (&mut self.phone, event.repeat) {
                        self.showing = !self.showing && phone.machine.soc.i2c.camera.scene.picture.is_none();
                        phone.machine.soc.show_camera(None);
                        self.message = if self.showing { "Drop a picture here for the camera to see." } else { "The camera sees a landscape." }.into();
                    }
                } else if self.ctrl && down && event.logical_key == Pressed::Character("u".into()) {
                    if !event.repeat {
                        let on = matches!(self.hearing, Hearing::Nothing);
                        self.hearing = if on { Hearing::Computer(None) } else { Hearing::Nothing };
                        self.message = if on { "The phone hears your microphone when it records." } else { "The phone's microphone hears nothing." }.into();
                    }
                } else if self.ctrl && down && event.logical_key == Pressed::Character("w".into()) {
                    if let (Some(phone), false) = (&mut self.phone, event.repeat) {
                        self.message = if phone.osmocom.is_some() {
                            terminal::OSMOCOM.into()
                        } else {
                            // Also for the next firmware dropped here.
                            self.wishes.internet = !phone.online();
                            phone.go_online(self.wishes.internet);
                            if self.wishes.internet { ONLINE.into() } else { "The phone opens only its start page and your files.".into() }
                        };
                    }
                } else if self.ctrl && down && event.logical_key == Pressed::Character("p".into()) {
                    if let (Some(phone), false) = (&mut self.phone, event.repeat) {
                        let soc = &mut phone.machine.soc;
                        soc.set_charger(!soc.cbus.charger());
                    }
                } else if let (true, true, Pressed::Named(way @ (NamedKey::ArrowUp | NamedKey::ArrowDown))) = (self.ctrl, down, &event.logical_key) {
                    if let Some(phone) = &mut self.phone {
                        let battery = &mut phone.machine.soc.cbus.battery;
                        let left = battery.percent();
                        battery.set_percent(if *way == NamedKey::ArrowUp { left + 5 } else { left.saturating_sub(5) });
                    }
                } else if self.ctrl && down && (event.repeat || self.network(&event.logical_key)) {
                } else if self.ctrl && down {
                    if matches!(&event.logical_key, Pressed::Character(c) if c.as_str() == "r") && !event.repeat {
                        self.release_all();
                        self.message.clear();
                        if let Some(phone) = &mut self.phone {
                            phone.restart();
                        }
                    }
                } else {
                    self.typed(event.physical_key, control(&event.logical_key), down);
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.mouse = (position.x, position.y),
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => self.click(state == ElementState::Pressed),
            // A key let go while the window has no focus would stay down.
            WindowEvent::Focused(false) => self.release_all(),
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.draw() {
                    eprintln!("bb5-desktop: cannot draw: {e}");
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if !self.dropped.is_empty() {
            self.take_dropped();
        }
        self.texts();
        let line = self.phone.as_ref().filter(|p| !p.crashed).map(|p| Line::of(&p.machine)).filter(|l| l.hang_up);
        let mut title = match self.phone.as_ref().and_then(|p| p.name.as_ref()) {
            Some(name) => format!("Nokia 6555 {name}"),
            None => "Nokia 6555".into(),
        };
        if self.phone.as_ref().is_some_and(Phone::online) {
            title += " (real internet)";
        }
        match (line, &self.texted) {
            (Some(line), _) => title += &format!(": {}", line.text.trim_end_matches('.')),
            (None, Some(to)) => title += &format!(": Text to {to}"),
            _ => {}
        }
        if let (true, Some((window, _))) = (title != self.title, &self.window) {
            window.set_title(&title);
            self.title = title;
            if self.message == BUSY {
                self.message.clear();
            }
        }
        if let Some(outside) = self.phone.as_ref().and_then(|p| p.machine.soc.dsp.outside.as_ref()) {
            if outside.alive() && self.message == NO_OSMOCOM {
                self.message.clear();
            } else if !outside.alive() && self.message.is_empty() {
                self.message = NO_OSMOCOM.into();
            }
        }
        self.hear();
        let mut message = &self.message;
        let stopped;
        if let Some(phone) = &mut self.phone {
            if !phone.crashed {
                let began = self.began;
                let now = || began.elapsed().as_secs_f64() * 1000.0;
                let stop = match &mut phone.osmocom {
                    Some(osmocom) => phone.pace.run_with(&mut phone.machine, 12.0, now, |m| osmocom.exchange(m)),
                    None => phone.pace.run(&mut phone.machine, 12.0, now),
                };
                phone.fetch();
                phone.crashed = !matches!(stop, Stop::Budget | Stop::PowerOff);
                // Collected for the command line's reports only; they would grow without end here.
                phone.machine.soc.dsp.log.clear();
                let heard = phone.machine.soc.take_sound();
                if let Some(sound) = &self.sound {
                    sound.push(&heard);
                }
                phone.machine.soc.trace.messages.clear();
                if let Some(text) = describe(stop) {
                    stopped = text;
                    self.message.clone_from(&stopped);
                    message = &stopped;
                } else if self.message.starts_with("The phone is off") {
                    self.message.clear();
                    message = &self.message;
                }
            }
        } else if message.is_empty() {
            self.message = "Drop a firmware zip here.".into();
            message = &self.message;
        }
        let pressed = self.held.iter().copied().chain(self.clicked).collect();
        let left = self.began.elapsed().as_millis() / 40 % 2 == 0;
        if self.picture.update(self.phone.as_ref().map(|p| &p.machine), message, pressed, left) {
            if let Some((window, _)) = &self.window {
                window.request_redraw();
            }
        }
        events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(2)));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.close();
    }
}

fn open_sound() -> Option<sound::Sound> {
    sound::Sound::open().map_err(|e| eprintln!("bb5-desktop: no sound: {e}")).ok()
}

fn main() {
    let (mut open, mut new, mut wishes) = (None, false, Wishes::default());
    let mut caller = String::new();
    let mut pictures = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--new") => new = true,
            Some("--no-sim") => wishes.no_sim = true,
            Some("--internet") => wishes.internet = true,
            Some("--osmocom") => wishes.osmocom = true,
            Some("--phone") => match args.next().and_then(|a| a.into_string().ok()) {
                Some(name) if fit(&name) => wishes.name = Some(name),
                _ => {
                    eprintln!("bb5-desktop: a phone's name has letters, digits, - and _ only.");
                    std::process::exit(1);
                }
            },
            Some(what @ ("--card" | "--sim" | "--camera" | "--microphone" | "--share" | "--pictures")) => {
                let to = match what {
                    "--sim" => &mut wishes.sim,
                    "--card" => &mut wishes.card,
                    "--microphone" => &mut wishes.microphone,
                    "--share" => &mut wishes.share,
                    "--pictures" => &mut pictures,
                    _ => &mut wishes.camera,
                };
                *to = args.next().map(PathBuf::from);
                if to.is_none() {
                    eprintln!("{USAGE}");
                    std::process::exit(1);
                }
            }
            Some("--network") => {
                wishes.network = args.next().and_then(|a| Settings::parse(a.to_str()?));
                if wishes.network.is_none() {
                    eprintln!("{USAGE}");
                    std::process::exit(1);
                }
            }
            Some("--caller") => match args.next().and_then(|a| a.into_string().ok()) {
                Some(number) => caller = number,
                None => {
                    eprintln!("{USAGE}");
                    std::process::exit(1);
                }
            },
            Some(a) if a.starts_with('-') => {
                println!("{USAGE}");
                std::process::exit((a != "--help" && a != "-h") as i32);
            }
            _ => open = Some(PathBuf::from(arg)),
        }
    }
    if wishes.osmocom && (wishes.share.is_some() || wishes.internet || pictures.is_some()) {
        eprintln!("bb5-desktop: --share, --internet and --pictures need the made-up network, not --osmocom.");
        std::process::exit(1);
    }
    if let Some(folder) = pictures.as_ref().filter(|p| !p.is_dir()) {
        eprintln!("bb5-desktop: {} is not a folder.", folder.display());
        std::process::exit(1);
    }
    let mut app = App {
        open,
        new,
        wishes,
        showing: false,
        dropped: Vec::new(),
        phone: None,
        window: None,
        picture: Picture::default(),
        message: String::new(),
        title: String::new(),
        terminal: terminal::listen(),
        pictures,
        teller: terminal::Teller::default(),
        texted: None,
        caller,
        held: Vec::new(),
        places: Vec::new(),
        clicked: None,
        mouse: (0.0, 0.0),
        ctrl: false,
        sound: open_sound(),
        hearing: Hearing::Nothing,
        began: Instant::now(),
    };
    if let Err(e) = EventLoop::new().and_then(|events| events.run_app(&mut app)) {
        eprintln!("bb5-desktop: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_the_folder() {
        for wrong in ["", ".", "..", "a/b", "../a", "a\\b", "a.b", "unreadable", "a b", "a\0"] {
            assert!(!fit(wrong), "{wrong}");
        }
        assert!(fit("anna") && fit("Bj\u{f6}rn-2_"));
        assert_eq!(own_file(Path::new("/a/RM-289.zip"), Some("anna"), "sim"), Path::new("/a/RM-289.anna.sim"));
        assert_eq!(own_file(Path::new("/a/RM-289.zip"), None, "sim"), Path::new("/a/RM-289.sim"));
    }

    #[test]
    fn one_window_for_a_phone() {
        let path = std::env::temp_dir().join(format!("bb5-{}.lock", std::process::id()));
        let first = lock(&path, "anna").unwrap();
        assert_eq!(lock(&path, "anna").unwrap_err(), "The phone anna is open in another window.");
        drop(first);
        lock(&path, "anna").unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn named_phones_have_cards_of_their_own() {
        assert!(new_sim(None).fingerprint() == Sim::new().fingerprint());
        assert!(new_sim(Some("anna")).fingerprint() != new_sim(Some("anna")).fingerprint());
    }
}

//! Two phones that call and text each other through Osmocom's network. Reads the firmware package from
//! `BB5_FIRMWARE`, as `boot.rs` does, and needs the network that `osmocom/network start` starts.
#![cfg(target_os = "linux")]

use bb5_core::controls::Key;
use bb5_core::osmocom::{attach, Osmocom};
use bb5_core::sim::Sim;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::{frontend, Machine, Stop};
use bb5_fw::Package;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Osmocom's register of subscribers answers here.
const REGISTER: &str = "127.0.0.1:4258";

type Act = Box<dyn FnOnce(&mut Machine) + Send>;

/// A phone that runs in a thread of its own, at the network's pace.
struct Phone {
    name: &'static str,
    subscriber: u64,
    acts: Sender<Act>,
}

impl Phone {
    fn start(name: &'static str, flash: Vec<u8>, subscriber: u64) -> Phone {
        let (acts, todo) = channel::<Act>();
        std::thread::spawn(move || {
            let mut m = Machine::new(flash);
            m.soc.simif.sim = Some(Sim::with_subscriber(subscriber));
            assert!(m.set_clock(frontend::parse_time("2026-12-25 14:30").unwrap()));
            attach(&mut m);
            m.soc.dsp.outside.as_mut().unwrap().verbose = true;
            let (mut worst, mut told) = (0, Instant::now());
            frontend::switch_on(&mut m);
            let mut network = Osmocom::open().unwrap();
            loop {
                loop {
                    match todo.try_recv() {
                        Ok(act) => act(&mut m),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(_) => return,
                    }
                }
                let leash = network.exchange(&mut m);
                worst = worst.max(leash.unwrap_or(0));
                if told.elapsed().as_secs() >= 1 {
                    if worst > CPU_HZ / 2 {
                        eprintln!("  {name} is up to {:.1} s behind", worst as f64 / CPU_HZ as f64);
                    }
                    (worst, told) = (0, Instant::now());
                }
                match leash {
                    Some(0) => network.wait(),
                    leash => match m.run(leash.unwrap_or(u64::MAX).min(CPU_HZ / 1000)) {
                        Stop::Budget => {}
                        Stop::PowerOff => network.wait(),
                        stop => panic!("{name}: {stop:?}"),
                    },
                }
                m.soc.dsp.log.clear();
            }
        });
        Phone { name, subscriber, acts }
    }

    fn with<T: Send + 'static>(&self, act: impl FnOnce(&mut Machine) -> T + Send + 'static) -> T {
        let (tell, told) = channel();
        self.acts.send(Box::new(move |m| drop(tell.send(act(m))))).expect("the phone has crashed");
        told.recv().expect("the phone has crashed")
    }

    fn cycles(&self) -> u64 {
        self.with(|m| m.soc.cycles)
    }

    /// Let this phone's time go on.
    fn wait(&self, tenths: u64) {
        let end = self.cycles() + tenths * CPU_HZ / 10;
        while self.cycles() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn tap(&self, keys: &str) {
        for key in keys.split(' ') {
            let key = Key::parse(key).unwrap();
            self.with(move |m| key.set(m, true));
            self.wait(1);
            self.with(move |m| key.set(m, false));
            self.wait(5);
        }
    }

    fn dial(&self, number: &str) {
        self.tap(&number.chars().map(|c| match c { '*' => "star".into(), '#' => "hash".into(), c => c.to_string() }).collect::<Vec<_>>().join(" "));
    }

    /// Wait for something, in seconds at most.
    #[track_caller]
    fn until(&self, seconds: u64, what: &str, done: impl Fn(&mut Machine) -> bool + Copy + Send + 'static) {
        let start = self.cycles();
        while !self.with(done) {
            if self.cycles() > start + seconds * CPU_HZ {
                self.show("failed");
                panic!("{}: not {what}", self.name);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        eprintln!("{}: {what} after {:.1} s", self.name, (self.cycles() - start) as f64 / CPU_HZ as f64);
    }

    /// Keep the main display's picture, if there is a folder for it.
    fn show(&self, as_what: &str) {
        let Ok(folder) = std::env::var("BB5_PICTURES") else { return };
        let picture = self.with(|m| {
            let panel = &m.soc.lcd.panels[0];
            let head = format!("P6 {} {} 255\n", panel.width, panel.pixels.len() / panel.width).into_bytes();
            head.into_iter().chain(panel.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])).collect::<Vec<u8>>()
        });
        std::fs::write(format!("{folder}/{}-{as_what}.ppm", self.name), picture).unwrap();
    }

    /// The number that the network has given this phone's card.
    fn number(&self) -> Option<String> {
        let mut register = TcpStream::connect(REGISTER).unwrap();
        register.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        write!(register, "show subscriber imsi 00101{:010}\n", self.subscriber).unwrap();
        let (mut answer, mut bytes) = (Vec::new(), [0; 1024]);
        while let Ok(n @ 1..) = register.read(&mut bytes) {
            answer.extend(&bytes[..n]);
        }
        let answer = String::from_utf8_lossy(&answer);
        answer.lines().find_map(|l| l.trim().strip_prefix("MSISDN: ")).map(|n| n.trim().to_string())
    }
}

/// Whether the phone made a sound since the last time.
fn rings(m: &mut Machine) -> bool {
    m.soc.take_sound().iter().flatten().any(|s| s.unsigned_abs() > 1000)
}

/// Whether the phone has these words in memory, as it keeps those on its screen.
fn holds(m: &Machine, words: &str) -> bool {
    let wide: Vec<u8> = words.encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.soc.sdram.windows(wide.len()).step_by(2).any(|w| w == wide)
}

/// Whether the phone is on a channel of its own that has room for speech.
fn talks(m: &mut Machine) -> bool {
    m.soc.dsp.speaking()
}

/// The network has one cell, and this computer time for two phones.
static TURN: Mutex<()> = Mutex::new(());

fn firmware(version: &str) -> Option<(Vec<u8>, MutexGuard<'static, ()>)> {
    let Ok(firmware) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return None;
    };
    if TcpStream::connect(REGISTER).is_err() {
        eprintln!("SKIPPED: Osmocom's network does not run; osmocom/network start starts it");
        return None;
    }
    let package = Package::from_zip(&std::fs::read(firmware).unwrap()).unwrap();
    let flash = package.select(Some(version)).unwrap().flash(64 << 20).unwrap().bytes;
    Some((flash, TURN.lock().unwrap_or_else(|e| e.into_inner())))
}

#[test]
fn calls() {
    try_calls("03.43");
}

#[test]
fn calls_with_the_older_firmware() {
    try_calls("03.31");
}

#[test]
fn texts() {
    try_texts("03.43");
}

#[test]
fn texts_with_the_older_firmware() {
    try_texts("03.31");
}

/// Two new phones, at their idle screens, and their numbers.
fn two_phones(flash: Vec<u8>) -> ([Phone; 2], [String; 2]) {
    let new = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64 % 5_000_000_000;
    let phones = [Phone::start("anna", flash.clone(), new), Phone::start("ben", flash, new + 5_000_000_000)];

    // Both register, as soon as they are started.
    let begun = Instant::now();
    let numbers = phones.each_ref().map(|phone| loop {
        if let Some(number) = phone.number() {
            eprintln!("{} has {number} after {} s, {} s of its own", phone.name, begun.elapsed().as_secs(), phone.cycles() / CPU_HZ);
            break number;
        }
        if begun.elapsed() > Duration::from_secs(240) {
            phone.show("failed");
            panic!("{} does not register", phone.name);
        }
        std::thread::sleep(Duration::from_millis(500));
    });
    for phone in &phones {
        phone.until(60, "started", |m| m.soc.cycles > 50 * CPU_HZ);
        phone.tap("end");
        phone.wait(50);
        phone.show("idle");
    }
    (phones, numbers)
}

fn try_calls(version: &str) {
    let Some((flash, _turn)) = firmware(version) else { return };
    let (phones, numbers) = two_phones(flash);
    let [anna, ben] = &phones;

    // One calls the other, which takes it; then either hangs up.
    for (from, to, number, first) in [(anna, ben, &numbers[1], ben), (ben, anna, &numbers[0], ben)] {
        to.with(rings);
        from.dial(number);
        from.tap("send");
        to.until(20, "ringing", rings);
        from.show("calling");
        to.show("called");
        to.tap("send");
        from.until(10, "in the call", talks);
        to.until(10, "in the call", talks);
        from.wait(15);
        to.with(rings);
        from.wait(15);
        assert!(!to.with(rings), "still ringing");
        assert!(from.with(talks) && to.with(talks), "the call ends by itself");
        from.show("in-call");
        first.tap("end");
        let second = if std::ptr::eq(first, from) { to } else { from };
        second.until(10, "out of the call", |m| !talks(m));
        first.until(10, "out of the call", |m| !talks(m));
        anna.wait(40);
        ben.wait(40);
    }

    // The other does not take it.
    anna.dial(&numbers[1]);
    anna.tap("send");
    ben.with(rings);
    ben.until(20, "ringing", rings);
    ben.tap("end");
    anna.until(15, "out of the call", |m| !talks(m));
    anna.show("refused");
    anna.wait(40);

    // Its own number, by the network's answer to a code.
    anna.dial("*#100#");
    anna.tap("send");
    anna.wait(50);
    anna.show("own-number");
    let own = numbers[0].clone();
    assert!(anna.with(move |m| holds(m, &format!("Your extension is {own}"))), "the phone does not tell its number");
    anna.tap("end end");
    anna.wait(20);
}

fn try_texts(version: &str) {
    let Some((flash, _turn)) = firmware(version) else { return };
    let (phones, numbers) = two_phones(flash);
    let [anna, ben] = &phones;

    // Write a text, starting at the menu.
    let write = |to: &str, keys: &str| {
        anna.tap("end end end end");
        anna.wait(20);
        anna.tap("select");
        anna.wait(5);
        for key in ["up", "select", "select", "select"] {
            anna.tap(key);
            anna.wait(5);
        }
        anna.dial(to);
        anna.tap("down");
        anna.tap(keys);
        anna.show("written");
        anna.tap("select");
    };
    write(&numbers[1], "6 6 6");
    ben.with(rings);
    ben.until(30, "told of the text", rings);
    ben.wait(40);
    ben.show("text");
    ben.tap("select");
    ben.wait(20);
    ben.show("read");
    // Answer it.
    anna.wait(30);
    anna.with(rings);
    ben.tap("select");
    ben.wait(20);
    ben.tap("4");
    ben.wait(10);
    ben.tap("2 select");
    anna.until(30, "told of the answer", rings);
    anna.wait(40);
    anna.show("text");
    anna.tap("select");
    anna.wait(20);
    anna.show("read");
    assert!(anna.with(|m| holds(m, "Ga")), "the answer is not there");

    // Texts to a phone that is off wait for it.
    ben.tap("end end end");
    let off = |m: &mut Machine| m.soc.cbus.off;
    let hold = |tenths| {
        ben.with(|m| Key::parse("end").unwrap().set(m, true));
        ben.wait(tenths);
        ben.with(|m| Key::parse("end").unwrap().set(m, false));
    };
    hold(40);
    ben.until(30, "off", off);
    write(&numbers[1], "2 8 9");
    anna.wait(100);
    anna.show("sent-to-none");
    assert!(ben.with(off));
    hold(20);
    ben.with(rings);
    ben.until(30, "on", |m| !m.soc.cbus.off);
    ben.until(120, "in the network again", |m| m.soc.dsp.outside.as_ref().is_some_and(|o| o.joined()));
    // The first try comes before its software has room for texts. If the second fails as well, the network's next ones
    // come every half minute.
    // Looking through its memory holds the phone up, so not all the time.
    let tries = (1..=80).find(|_| {
        ben.wait(30);
        ben.with(|m| holds(m, "Atw"))
    });
    eprintln!("ben: given the text after {} s", 3 * tries.expect("the text does not come"));
    ben.wait(30);
    ben.show("text-after");
    ben.tap("select");
    ben.wait(20);
    ben.show("read-after");
    assert!(ben.with(|m| holds(m, "Atw")), "the text is not there");
}

//! The real firmware, used as a person would use it. `BB5_FIRMWARE` names the package; without it these
//! tests are skipped, and say so. Use `--release`.
//!
//! Besides what each test looks for, a `Story` compares the whole phone at named points with what an
//! earlier version recorded in `tests/fingerprints`: memory, registers, displays, sound and the count of
//! instructions. The emulator leaves nothing to chance, so a change that is not meant to change the phone's
//! behaviour, such as a faster processor, must leave them all as they are. After a change that is meant to,
//! BB5_RECORD=1 records them anew.

mod boot;
mod camera;
mod contacts;
mod files;
mod internet;
mod java;
mod mail;
mod microphone;
mod network;
mod pictures;
mod texts;

use bb5_core::controls::Key;
use bb5_core::sim::Sim;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::state::{hash, HASH_START};
use bb5_core::{frontend, Machine, Stop};
use bb5_fw::Package;
use std::path::PathBuf;

/// The two versions in the package. Their programs have other object numbers.
const NEWER: &str = "03.43";
const OLDER: &str = "03.31";

/// A version of the firmware as a phone's flash holds it.
fn flash(version: &str) -> Option<Vec<u8>> {
    let Ok(path) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return None;
    };
    let package = Package::from_zip(&std::fs::read(path).unwrap()).unwrap();
    Some(package.select(Some(version)).unwrap().flash(64 << 20).unwrap().bytes)
}

/// A new phone with a SIM card and the time, 25 December 2026, 14:30, as a front end would give it.
fn new_phone(version: &str) -> Option<Machine> {
    let mut m = Machine::new(flash(version)?);
    m.soc.simif.sim = Some(Sim::new());
    assert!(m.set_clock(frontend::parse_time("2026-12-25 14:30").unwrap()));
    Some(m)
}

/// Run for some tenths of a second.
#[track_caller]
fn wait(m: &mut Machine, tenths: u64) {
    assert_eq!(m.run(tenths * CPU_HZ / 10), Stop::Budget);
}

/// Run up to a time since the phone was new.
#[track_caller]
fn run_to(m: &mut Machine, seconds: u64) {
    assert_eq!(m.run(seconds * CPU_HZ - m.soc.cycles), Stop::Budget);
}

/// Press a key for a tenth of a second, and wait for some more tenths.
#[track_caller]
fn tap(m: &mut Machine, name: &str, tenths: u64) {
    let key = Key::parse(name).unwrap();
    key.set(m, true);
    wait(m, 1);
    key.set(m, false);
    wait(m, tenths);
}

/// Part of the main display.
fn picture(m: &Machine, rows: std::ops::Range<usize>, columns: std::ops::Range<usize>) -> Vec<u32> {
    let panel = &m.soc.lcd.panels[0];
    rows.flat_map(|y| panel.pixels[y * panel.width..][columns.clone()].to_vec()).collect()
}

struct Story {
    name: String,
    file: PathBuf,
    before: Vec<String>,
    points: Vec<String>,
    differs: Option<String>,
    sound: u64,
}

impl Story {
    fn new(name: &str, version: &str) -> Story {
        let name = format!("{name}-{version}");
        let file = PathBuf::from(format!("{}/tests/fingerprints/{name}.txt", env!("CARGO_MANIFEST_DIR")));
        let before = std::fs::read_to_string(&file).unwrap_or_default().lines().map(String::from).collect();
        Story { name, file, before, points: vec![], differs: None, sound: HASH_START }
    }

    /// The sound since the last call, which counts at the next point.
    fn sound(&mut self, m: &mut Machine) -> Vec<[i16; 2]> {
        let sound = m.soc.take_sound();
        let bytes: Vec<u8> = sound.iter().flatten().flat_map(|s| s.to_le_bytes()).collect();
        self.sound = hash(self.sound, &bytes);
        sound
    }

    fn point(&mut self, m: &Machine, what: &str) {
        let digest = hash(m.fingerprint(), &self.sound.to_le_bytes());
        let seconds = m.soc.cycles as f64 / CPU_HZ as f64;
        self.points.push(format!("{seconds:7.2} s {:>11} instructions {digest:016x} {what}", m.cpu.instructions));
        let (now, i) = (self.points.last().unwrap(), self.points.len() - 1);
        let before = self.before.get(i).map_or("nothing", String::as_str);
        if now != before && self.differs.is_none() && std::env::var_os("BB5_RECORD").is_none() {
            let last = i.checked_sub(1).map_or("the start", |i| &self.points[i]);
            let differs = format!("{} differs from the recorded run.\n  still alike: {last}\n  now:      {now}\n  recorded: {before}", self.name);
            // At once, as the test may not come to its end.
            eprintln!("{differs}");
            self.differs = Some(differs);
        }
    }

    /// Fails if a point was not as recorded. Last, so that what the test itself looks for comes first.
    fn end(self) {
        if std::env::var_os("BB5_RECORD").is_some() {
            std::fs::write(&self.file, self.points.join("\n") + "\n").unwrap();
            return;
        }
        if let Some(differs) = self.differs {
            panic!("{differs}");
        }
        assert_eq!(self.points.len(), self.before.len(), "{} has other points than the recorded run", self.name);
    }
}

//! The pretend network with the real firmware: signal, name, and calls in both directions. Reads the
//! firmware package from `BB5_FIRMWARE`, as `boot.rs` does.

use bb5_core::controls::Key;
use bb5_core::network::{Network, Settings, Stage};
use bb5_core::sim::Sim;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::{frontend, Machine, Stop};
use bb5_fw::Package;

fn wait(m: &mut Machine, tenths: u64) {
    assert_eq!(m.run(tenths * CPU_HZ / 10), Stop::Budget);
}

fn tap(m: &mut Machine, key: &str) {
    let key = Key::parse(key).unwrap();
    key.set(m, true);
    wait(m, 1);
    key.set(m, false);
    wait(m, 5);
}

/// Wait for something, in seconds at most.
#[track_caller]
fn until(m: &mut Machine, seconds: u64, or: &str, done: impl Fn(&Machine) -> bool) {
    let end = m.soc.cycles + seconds * CPU_HZ;
    while !done(m) {
        assert!(m.soc.cycles < end, "{or}");
        wait(m, 5);
    }
}

/// The loudest sample since the last call.
fn loudness(m: &mut Machine) -> u16 {
    m.soc.take_sound().iter().flatten().map(|s| s.unsigned_abs()).max().unwrap_or(0)
}

/// Part of the main display.
fn picture(m: &Machine, rows: std::ops::Range<usize>, columns: std::ops::Range<usize>) -> Vec<u32> {
    let panel = &m.soc.lcd.panels[0];
    rows.flat_map(|y| panel.pixels[y * panel.width..][columns.clone()].to_vec()).collect()
}

#[test]
fn signal_and_calls() {
    try_firmware("03.43");
}

/// Whose servers have other object numbers.
#[test]
fn signal_and_calls_with_the_older_firmware() {
    try_firmware("03.31");
}

fn try_firmware(version: &str) {
    let Ok(firmware) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let package = Package::from_zip(&std::fs::read(firmware).unwrap()).unwrap();
    let mut m = Machine::new(package.select(Some(version)).unwrap().flash(64 << 20).unwrap().bytes);
    m.soc.simif.sim = Some(Sim::new());
    assert!(m.set_clock(frontend::parse_time("2026-12-25 14:30").unwrap()));
    frontend::switch_on(&mut m);
    while m.soc.cycles < 47 * CPU_HZ {
        wait(&mut m, 50);
    }

    // The bars and the name go away with the network.
    let bars = |m: &Machine| picture(m, 1..20, 0..34);
    let name = |m: &Machine| picture(m, 24..44, 0..80);
    let with = (bars(&m), name(&m));
    let settings = m.soc.dsp.network.settings().clone();
    m.soc.with_network(|n, _| n.set(Settings { on: false, ..settings.clone() }));
    // The older firmware takes away bar after bar.
    wait(&mut m, 120);
    let without = (bars(&m), name(&m));
    assert!(with.0 != without.0 && with.1 != without.1, "no sign of the network");
    m.soc.with_network(|n, _| n.set(settings));
    // The phone looks for it now and then, less and less often.
    until(&mut m, 60, "the network does not come back", |m| (bars(m), name(m)) == with);

    // Call out; the other end takes it, the phone hangs up.
    let stage = |m: &Machine| m.soc.dsp.network.stage();
    for key in ["end", "5", "5", "5", "1", "2", "3", "4", "send"] {
        tap(&mut m, key);
    }
    until(&mut m, 8, "it does not ring at the other end", |m| stage(m) == Stage::RingingThere);
    assert_eq!((stage(&m), m.soc.dsp.network.number()), (Stage::RingingThere, "5551234"));
    m.soc.with_network(|n, _| n.answer());
    wait(&mut m, 20);
    tap(&mut m, "7");
    assert_eq!(stage(&m), Stage::Connected);
    tap(&mut m, "end");
    assert_eq!(stage(&m), Stage::None);
    wait(&mut m, 20);

    // Be called: the phone rings, takes it, and the other end hangs up.
    loudness(&mut m);
    m.soc.with_network(|n, now| n.ring("5559876", now));
    until(&mut m, 8, "the phone is not called", |m| stage(m) == Stage::RingingHere);
    wait(&mut m, 10);
    assert!(loudness(&mut m) > 1000, "the phone does not ring");
    tap(&mut m, "send");
    assert_eq!(stage(&m), Stage::Connected);
    wait(&mut m, 10);
    loudness(&mut m);
    wait(&mut m, 10);
    assert!(loudness(&mut m) < 100, "still ringing");

    // Saved during the call, the phone goes on in it.
    let saved = m.save();
    let flash = m.soc.nor.bytes.clone();
    let sim = m.soc.simif.sim.take();
    let mut m = Machine::new(flash);
    m.soc.simif.sim = sim;
    m.load(&saved).unwrap();
    m.soc.with_network(|n: &mut Network, now| n.hang_up(now));
    wait(&mut m, 40);
    assert_eq!(stage(&m), Stage::None);
    assert!((bars(&m), name(&m)) == with, "not back at the idle screen");

    // A number that is withheld, and a call that the phone does not take.
    m.soc.with_network(|n, now| n.ring("", now));
    until(&mut m, 8, "the phone is not called", |m| stage(m) == Stage::RingingHere);
    tap(&mut m, "end");
    wait(&mut m, 5);
    assert_eq!(stage(&m), Stage::None);
    wait(&mut m, 30);

    // The other end is busy, which the phone says, and gives up.
    for key in ["5", "5", "5", "send"] {
        tap(&mut m, key);
    }
    until(&mut m, 8, "it does not ring at the other end", |m| stage(m) == Stage::RingingThere);
    m.soc.with_network(|n, now| n.busy(now));
    wait(&mut m, 5);
    assert_eq!(stage(&m), Stage::None);

    // The network goes away during a call, and the phone notices.
    wait(&mut m, 60);
    tap(&mut m, "end");
    m.soc.with_network(|n, now| n.ring("1", now));
    until(&mut m, 8, "the phone is not called", |m| stage(m) == Stage::RingingHere);
    tap(&mut m, "send");
    m.soc.with_network(|n, _| n.set(Settings { on: false, ..Default::default() }));
    until(&mut m, 12, "the phone stays in the call", |m| name(m) == without.1);
}

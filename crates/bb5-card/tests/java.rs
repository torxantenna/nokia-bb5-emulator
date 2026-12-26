//! Runs a small Java program from the memory card on the real firmware. Build it with
//! `tools/midlet/build.sh`, set BB5_FIRMWARE to the zip and use `--release`; it takes under a minute.

use bb5_core::controls::Key;
use bb5_core::sim::Sim;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::{Machine, Stop, frontend};
use bb5_fw::Package;

const PROGRAM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/midlet/check.jar");
/// The bars at the top of the program's screen.
const BARS: [u32; 6] = [0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff];

fn run_to(m: &mut Machine, seconds: f64) {
    let end = (seconds * CPU_HZ as f64) as u64;
    assert_eq!(m.run(end - m.soc.cycles), Stop::Budget);
}

/// Press a key, and give the phone a little over a second.
fn tap(m: &mut Machine, name: &str) {
    let key = Key::parse(name).unwrap();
    key.set(m, true);
    assert_eq!(m.run(CPU_HZ / 10), Stop::Budget);
    key.set(m, false);
    assert_eq!(m.run(CPU_HZ * 5 / 4), Stop::Budget);
}

/// Whether the program's bars are on the screen.
fn shows_bars(m: &Machine) -> bool {
    let panel = &m.soc.lcd.panels[0];
    let bar = |i: usize| (i * 2 + 1) * panel.width / 12;
    // The display has fewer shades than the program asks for: compare the top bit of each colour.
    panel.pixels.chunks(panel.width).any(|row| BARS.iter().enumerate().all(|(i, c)| (row[bar(i)] ^ c) & 0x808080 == 0))
}

#[test]
fn runs_a_program_from_the_card() {
    let Ok(firmware) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let Ok(program) = std::fs::read(PROGRAM) else {
        eprintln!("SKIPPED: tools/midlet/build.sh was not run");
        return;
    };
    let package = Package::from_zip(&std::fs::read(firmware).unwrap()).unwrap();
    let mut m = Machine::new(package.select(None).unwrap().flash(64 << 20).unwrap().bytes);
    let mut card = bb5_card::blank(16 << 20).unwrap();
    bb5_card::add(&mut card, &bb5_card::place("check.jar"), &program, None).unwrap();
    m.soc.attach_card(card);
    m.soc.simif.sim = Some(Sim::new());
    assert!(m.set_clock(frontend::parse_time("2026-12-25 14:30").unwrap()));
    frontend::switch_on(&mut m);
    run_to(&mut m, 46.0);

    // The first key only hides the name of the network. Menu, My Stuff, Games & Apps, MEMORY CARD, Games, the program.
    for key in ["end", "select", "right", "right", "select", "down", "select", "select", "select"] {
        tap(&mut m, key);
    }
    assert!(!shows_bars(&m));
    tap(&mut m, "select");
    assert_eq!(m.run(3 * CPU_HZ), Stop::Budget);
    assert!(shows_bars(&m), "the program did not start");

    let before = m.soc.lcd.panels[0].changes;
    assert_eq!(m.run(2 * CPU_HZ), Stop::Budget);
    assert!(m.soc.lcd.panels[0].changes > before, "the picture stands still");

    m.soc.take_sound();
    tap(&mut m, "5");
    assert!(m.soc.take_sound().iter().any(|s| s[0].unsigned_abs() > 1000), "no tone");

    let key = Key::parse("7").unwrap();
    key.set(&mut m, true);
    assert_eq!(m.run(CPU_HZ / 2), Stop::Budget);
    key.set(&mut m, false);
    let looks = frontend::Looks::of(&m);
    assert!(looks.vibrating && looks.keypad && looks.screen == 100, "{looks:?}");
    assert_eq!(m.run(CPU_HZ), Stop::Budget);
    assert!(!frontend::Looks::of(&m).vibrating);

    tap(&mut m, "0");
    assert!(!shows_bars(&m), "the program did not end");
}

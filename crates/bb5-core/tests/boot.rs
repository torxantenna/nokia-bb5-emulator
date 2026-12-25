//! Boots the real firmware to its idle screen. Set BB5_FIRMWARE to the zip to run it, with
//! `--release`; it takes about a minute.

use bb5_core::controls::Key;
use bb5_core::frontend::switch_on;
use bb5_core::sim::Sim;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::{Machine, Stop};
use bb5_fw::Package;
use std::collections::BTreeSet;

fn run_to(m: &mut Machine, seconds: f64) {
    let end = (seconds * CPU_HZ as f64) as u64;
    assert_eq!(m.run(end - m.soc.cycles), Stop::Budget);
}

fn tap(m: &mut Machine, name: &str) {
    let key = Key::parse(name).unwrap();
    key.set(m, true);
    assert_eq!(m.run(CPU_HZ / 10), Stop::Budget);
    key.set(m, false);
}

fn colors(m: &Machine) -> usize {
    assert!(m.soc.lcd.panels[0].visible());
    m.soc.lcd.panels[0].pixels.iter().collect::<BTreeSet<_>>().len()
}

#[test]
fn starts_with_a_sim_card() {
    let Ok(path) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let package = Package::from_zip(&std::fs::read(path).unwrap()).unwrap();
    let mut m = Machine::new(package.select(None).unwrap().flash(64 << 20).unwrap().bytes);
    let mut sim = Sim::new();
    sim.add_contact("Zoë", "5550100").unwrap();
    m.soc.simif.sim = Some(sim);
    // 25 December 2026, 14:30, as a front end would give it.
    let time = bb5_core::frontend::parse_time("2026-12-25 14:30").unwrap();
    assert!(m.set_clock(time));
    switch_on(&mut m);
    // Neither a question nor the date and time: the idle screen, with its picture, comes by 45 s.
    run_to(&mut m, 45.0);
    assert!(colors(&m) > 1000, "{} colors", colors(&m));
    // The phone kept the time: it has not written the default one in its place.
    let flash = &m.soc.nor.bytes[0x01be_0000..0x01fc_0000];
    let default = [&[0xff, 0x30, 8, 0, 0, 0, 0xff, 0xff, 12, 0, 0, 0, 28, 0, 0, 0][..], &[0; 8], &[2, 0, 0, 0]].concat();
    assert!(!flash.windows(default.len()).any(|w| w == default), "the time was set back to the default");
    assert!(m.soc.simif.commands > 300, "{} commands to the card", m.soc.simif.commands);
    // It keeps what the phone knows of the network on the card, and the contacts are untouched.
    assert_eq!(m.soc.simif.sim.as_ref().unwrap().contacts().len(), 1);
    battery_and_charger(&mut m);
}

fn battery_and_charger(m: &mut Machine) {
    let now = m.soc.cycles as f64 / CPU_HZ as f64;
    m.soc.cbus.battery.set_percent(30);
    m.soc.set_charger(true);
    // It measures the charger, finds it good and switches the current on.
    run_to(m, now + 5.0);
    assert!(m.soc.cbus.current() < -200, "{} mA", m.soc.cbus.current());
    m.soc.set_charger(false);
    m.soc.cbus.battery.set_percent(0);
    let mut seconds = 0;
    while m.run(CPU_HZ) == Stop::Budget {
        seconds += 1;
        assert!(seconds < 90, "it did not switch itself off");
    }
    assert!(m.soc.cbus.off);
}

#[test]
fn boots_to_the_idle_screen_without_a_sim_card() {
    let Ok(path) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let package = Package::from_zip(&std::fs::read(path).unwrap()).unwrap();
    let flash = package.select(None).unwrap().flash(64 << 20).unwrap().bytes;
    let mut m = Machine::new(flash.clone());
    assert_eq!(switch_on(&mut m), Stop::Budget);
    run_to(&mut m, 24.0);

    let trace: Vec<_> = m.soc.trace.messages.iter().map(|(_, text)| text.as_str()).collect();
    for wanted in ["CBUS initialised", "DDR 32 MB configured", "NOR Flash 0 detected (Mfr: 00EC, Dev: 220C", "Sub-TOC 1 OK", "HW configuration in SDRAM"] {
        assert!(trace.iter().any(|t| t.contains(wanted)), "no trace message with {wanted:?}");
    }
    // "Start up phone without Smart Chip?" on a white screen.
    let question = m.soc.lcd.panels[0].pixels.clone();
    assert!((20..600).contains(&colors(&m)), "{} colors", colors(&m));

    // A restored phone goes on exactly like the original.
    let mut restored = Machine::new(flash);
    restored.load(&m.save()).unwrap();
    for m in [&mut m, &mut restored] {
        tap(m, "select");
        run_to(m, 26.0);
    }
    assert!(m.save() == restored.save(), "the restored phone went another way");
    drop(restored);

    // Leave the date and time as they are; the idle screen has a photo-like wallpaper.
    run_to(&mut m, 60.0);
    let wizard = m.soc.lcd.panels[0].pixels.clone();
    assert_ne!(question, wizard);
    tap(&mut m, "right-soft");
    run_to(&mut m, 68.0);
    assert_ne!(wizard, m.soc.lcd.panels[0].pixels);
    assert!(colors(&m) > 1000, "{} colors", colors(&m));
}

//! Boots the real firmware to its idle screen. Set BB5_FIRMWARE to the zip to run it, with
//! `--release`; it takes about a minute.

use bb5_core::controls::Key;
use bb5_core::frontend::switch_on;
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
fn boots_to_the_idle_screen() {
    let Ok(path) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let package = Package::from_zip(&std::fs::read(path).unwrap()).unwrap();
    let flash = package.select(None).unwrap().flash(64 << 20).unwrap().bytes;
    let mut m = Machine::new(flash.clone());
    assert_eq!(switch_on(&mut m), Stop::Budget);
    run_to(&mut m, 18.5);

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
        run_to(m, 20.0);
    }
    assert!(m.save() == restored.save(), "the restored phone went another way");
    drop(restored);

    // Leave the date and time as they are; the idle screen has a photo-like wallpaper.
    run_to(&mut m, 45.2);
    let wizard = m.soc.lcd.panels[0].pixels.clone();
    assert_ne!(question, wizard);
    tap(&mut m, "right-soft");
    run_to(&mut m, 55.0);
    assert_ne!(wizard, m.soc.lcd.panels[0].pixels);
    assert!(colors(&m) > 1000, "{} colors", colors(&m));
}

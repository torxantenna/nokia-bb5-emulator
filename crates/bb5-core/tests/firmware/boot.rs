//! Switches the phone on, with and without a SIM card.

use super::*;
use bb5_core::frontend::switch_on;
use std::collections::BTreeSet;

fn colors(m: &Machine) -> usize {
    assert!(m.soc.lcd.panels[0].visible());
    m.soc.lcd.panels[0].pixels.iter().collect::<BTreeSet<_>>().len()
}

#[test]
fn starts_with_a_sim_card() {
    with_a_sim_card(NEWER);
}

#[test]
fn starts_with_the_older_firmware() {
    with_a_sim_card(OLDER);
}

fn with_a_sim_card(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("boot", version);
    m.soc.simif.sim.as_mut().unwrap().add_contact("Zoë", "5550100").unwrap();
    switch_on(&mut m);
    // Neither a question nor the date and time: the idle screen, with its picture, comes by 45 s.
    run_to(&mut m, 45);
    assert!(colors(&m) > 1000, "{} colors", colors(&m));
    // The phone kept the time: it has not written the default one in its place.
    let flash = &m.soc.nor.bytes[0x01be_0000..0x01fc_0000];
    let default = [&[0xff, 0x30, 8, 0, 0, 0, 0xff, 0xff, 12, 0, 0, 0, 28, 0, 0, 0][..], &[0; 8], &[2, 0, 0, 0]].concat();
    assert!(!flash.windows(default.len()).any(|w| w == default), "the time was set back to the default");
    assert!(m.soc.simif.commands > 300, "{} commands to the card", m.soc.simif.commands);
    // It keeps what the phone knows of the network on the card, and the contacts are untouched.
    assert_eq!(m.soc.simif.sim.as_ref().unwrap().contacts().len(), 1);
    story.point(&m, "idle");
    battery_and_charger(&mut m);
    story.point(&m, "off");
    story.end();
}

fn battery_and_charger(m: &mut Machine) {
    m.soc.cbus.battery.set_percent(30);
    m.soc.set_charger(true);
    // It measures the charger, finds it good and switches the current on.
    wait(m, 50);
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
    let Some(flash) = flash(NEWER) else { return };
    let mut story = Story::new("boot-without-sim", NEWER);
    let mut m = Machine::new(flash.clone());
    assert_eq!(switch_on(&mut m), Stop::Budget);
    run_to(&mut m, 24);
    story.point(&m, "the question");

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
        tap(m, "select", 1);
        run_to(m, 26);
    }
    assert!(m.save() == restored.save(), "the restored phone went another way");
    drop(restored);

    // Leave the date and time as they are; the idle screen has a photo-like wallpaper.
    run_to(&mut m, 60);
    story.point(&m, "date and time");
    let wizard = m.soc.lcd.panels[0].pixels.clone();
    assert_ne!(question, wizard);
    tap(&mut m, "right-soft", 1);
    run_to(&mut m, 68);
    assert_ne!(wizard, m.soc.lcd.panels[0].pixels);
    assert!(colors(&m) > 1000, "{} colors", colors(&m));
    story.point(&m, "idle");
    story.end();
}

//! Writes a contact, calls it, and finds it again after switching the phone off and on.

use super::*;
use bb5_core::network::Stage;

#[test]
fn contact_outlives_switching_off() {
    try_firmware(NEWER);
}

#[test]
fn contact_outlives_switching_off_with_the_older_firmware() {
    try_firmware(OLDER);
}

/// The list of names, without the row of symbols and the time.
fn names(m: &mut Machine) -> Vec<u32> {
    tap(m, "end", 15);
    tap(m, "down", 25);
    picture(m, 24..320, 0..240)
}

fn try_firmware(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("contacts", version);
    for (name, number) in [("Anna", "5550101"), ("Zoë Example", "5550100")] {
        m.soc.simif.sim.as_mut().unwrap().add_contact(name, number).unwrap();
    }
    frontend::switch_on(&mut m);
    run_to(&mut m, 46);
    let before = names(&mut m);

    // Options, Add New Contact; a first name, no last name, a number, Save.
    for key in ["left-soft", "down", "select", "6", "select", "select", "5", "5", "5", "select"] {
        tap(&mut m, key, 20);
    }
    tap(&mut m, "select", 10);
    story.point(&m, "saved");
    // It shows the contact, which the next key calls.
    wait(&mut m, 20);
    tap(&mut m, "select", 40);
    assert_eq!((m.soc.dsp.network.stage(), m.soc.dsp.network.number()), (Stage::RingingThere, "555"));
    tap(&mut m, "end", 30);
    let after = names(&mut m);
    assert!(after != before, "the contact is not in the list");
    story.point(&m, "in the list");

    tap(&mut m, "end", 15);
    Key::Power.set(&mut m, true);
    let mut tenths = 0;
    while m.run(CPU_HZ / 10) != Stop::PowerOff {
        tenths += 1;
        assert!(tenths < 200, "it does not switch itself off");
    }
    Key::Power.set(&mut m, false);
    story.point(&m, "off");
    m.power_on();
    frontend::switch_on(&mut m);
    wait(&mut m, 450);
    assert!(names(&mut m) == after, "the contact is gone");
    story.point(&m, "on again");
    story.end();
}

//! Runs a small Java program from the memory card. `tools/midlet` has its source.

use super::*;

const PROGRAM: &[u8] = include_bytes!("../data/check.jar");
/// The bars at the top of the program's screen.
const BARS: [u32; 6] = [0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff];

/// Whether the program's bars are on the screen.
fn shows_bars(m: &Machine) -> bool {
    let panel = &m.soc.lcd.panels[0];
    let bar = |i: usize| (i * 2 + 1) * panel.width / 12;
    // The display has fewer shades than the program asks for: compare the top bit of each colour.
    panel.pixels.chunks(panel.width).any(|row| BARS.iter().enumerate().all(|(i, c)| (row[bar(i)] ^ c) & 0x808080 == 0))
}

#[test]
fn runs_a_program_from_the_card() {
    try_firmware(NEWER);
}

#[test]
fn runs_a_program_with_the_older_firmware() {
    try_firmware(OLDER);
}

fn try_firmware(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("java", version);
    let mut card = bb5_card::blank(16 << 20).unwrap();
    bb5_card::add(&mut card, &bb5_card::place("check.jar"), PROGRAM, None).unwrap();
    m.soc.attach_card(card);
    frontend::switch_on(&mut m);
    run_to(&mut m, 46);

    // The first key only hides the name of the network. Menu, My Stuff, Games & Apps, MEMORY CARD, Games, the program.
    for key in ["end", "select", "right", "right", "select", "down", "select", "select", "select"] {
        tap(&mut m, key, 12);
    }
    assert!(!shows_bars(&m));
    tap(&mut m, "select", 12);
    assert_eq!(m.run(3 * CPU_HZ), Stop::Budget);
    assert!(shows_bars(&m), "the program did not start");
    story.point(&m, "the program runs");

    let before = m.soc.lcd.panels[0].changes;
    assert_eq!(m.run(2 * CPU_HZ), Stop::Budget);
    assert!(m.soc.lcd.panels[0].changes > before, "the picture stands still");

    story.sound(&mut m);
    tap(&mut m, "5", 12);
    assert!(story.sound(&mut m).iter().any(|s| s[0].unsigned_abs() > 1000), "no tone");

    let key = Key::parse("7").unwrap();
    key.set(&mut m, true);
    assert_eq!(m.run(CPU_HZ / 2), Stop::Budget);
    key.set(&mut m, false);
    let looks = frontend::Looks::of(&m);
    assert!(looks.vibrating && looks.keypad && looks.screen == 100, "{looks:?}");
    assert_eq!(m.run(CPU_HZ), Stop::Budget);
    assert!(!frontend::Looks::of(&m).vibrating);

    tap(&mut m, "0", 12);
    assert!(!shows_bars(&m), "the program did not end");
    story.point(&m, "it has ended");
    story.end();
}

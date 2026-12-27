//! Shows a picture and plays a tune from the memory card, and closes the fold.

use super::*;

const PICTURE: &[u8] = include_bytes!("../data/corners.png");
/// Eight notes of half a second.
const TUNE: &[u8] = include_bytes!("../data/tune.mid");

/// Whether the four colours of the picture are where they belong.
fn shows_picture(m: &Machine) -> bool {
    let panel = &m.soc.lcd.panels[0];
    let corners = [((60, 80), 0xff0000), ((180, 80), 0x00ff00), ((60, 240), 0x0000ff), ((180, 240), 0xffff00)];
    corners.iter().all(|((x, y), c)| (panel.pixels[y * panel.width + x] ^ c) & 0x808080 == 0)
}

#[test]
fn picture_and_tune_from_the_card() {
    try_firmware(NEWER);
}

#[test]
fn picture_and_tune_with_the_older_firmware() {
    try_firmware(OLDER);
}

fn try_firmware(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("files", version);
    let mut card = bb5_card::blank(16 << 20).unwrap();
    for (name, data) in [("corners.png", PICTURE), ("tune.mid", TUNE)] {
        bb5_card::add(&mut card, &bb5_card::place(name), data, None).unwrap();
    }
    m.soc.attach_card(card);
    frontend::switch_on(&mut m);
    run_to(&mut m, 46);

    // Closed, the phone switches its main display off; the outer one is always on.
    let visible = |m: &Machine| [0, 1].map(|i| m.soc.lcd.panels[i].visible());
    assert_eq!(visible(&m), [true, true]);
    tap(&mut m, "fold", 30);
    assert_eq!(visible(&m), [false, true]);
    story.point(&m, "closed");
    tap(&mut m, "fold", 30);
    assert_eq!(visible(&m), [true, true]);

    // The first key only hides the name of the network. Tones & Graphics, MEMORY CARD, Images, the picture.
    for key in ["end", "left", "select", "select"] {
        tap(&mut m, key, 20);
    }
    assert!(!shows_picture(&m));
    tap(&mut m, "select", 30);
    assert!(shows_picture(&m), "the picture is not shown");
    story.point(&m, "the picture");

    // Back at the card: Music, the tune.
    for key in ["right-soft", "right-soft", "down", "select"] {
        tap(&mut m, key, 20);
    }
    story.sound(&mut m);
    tap(&mut m, "select", 60);
    let sound = story.sound(&mut m);
    let loud = sound.chunks(4800).filter(|piece| piece.iter().any(|s| s[0].unsigned_abs() > 300)).count();
    assert!((30..50).contains(&loud), "the tune was heard for {loud} tenths of a second");
    story.point(&m, "the tune");
    story.end();
}

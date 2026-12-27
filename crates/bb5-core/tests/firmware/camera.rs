//! Takes a photo.

use super::*;
use bb5_core::soc::scene::Picture;

/// The corners of the picture held before the camera: top left, top right, bottom left, bottom right.
const CORNERS: [u32; 4] = [0xff0000, 0x00ff00, 0x0000ff, 0xffff00];

/// Whether the main display shows the picture, the right way up. It has fewer shades than the
/// picture: compare the top bit of each colour.
fn shows_picture(m: &Machine) -> bool {
    let panel = &m.soc.lcd.panels[0];
    let at = |x: usize, y: usize| panel.pixels[y * panel.width + x];
    let seen = [at(40, 100), at(180, 100), at(40, 220), at(180, 220)];
    seen.iter().zip(CORNERS).all(|(p, c)| (p ^ c) & 0x808080 == 0)
}

#[test]
fn takes_a_photo() {
    try_firmware(NEWER);
}

#[test]
fn takes_a_photo_with_the_older_firmware() {
    try_firmware(OLDER);
}

fn try_firmware(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("camera", version);
    let rgba: Vec<u8> = (0..80 * 100).flat_map(|i| (CORNERS[i / 80 / 50 * 2 + i % 80 / 40] << 8).to_be_bytes()).collect();
    m.soc.show_camera(Picture::new(80, 100, &rgba));
    frontend::switch_on(&mut m);
    run_to(&mut m, 46);

    // The first key only hides the name of the network. Menu, My Stuff, Multimedia.
    tap(&mut m, "end", 12);
    for key in ["select", "down", "left", "select", "down", "down", "select"] {
        tap(&mut m, key, 12);
    }
    assert!(!frontend::Looks::of(&m).camera && !shows_picture(&m));
    tap(&mut m, "select", 12);
    wait(&mut m, 20);
    assert!(frontend::Looks::of(&m).camera, "the camera does not run");
    assert!(shows_picture(&m), "nothing in the viewfinder");
    story.point(&m, "the viewfinder");

    // The firmware's own JPEG decoder shows the photo it has taken.
    tap(&mut m, "select", 12);
    wait(&mut m, 60);
    assert!(!frontend::Looks::of(&m).camera, "still taking the photo");
    assert!(shows_picture(&m), "the photo is not shown");
    story.point(&m, "the photo");
    story.end();
}

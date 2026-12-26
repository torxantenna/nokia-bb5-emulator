//! Takes a photo on the real firmware. Set BB5_FIRMWARE to the zip and use `--release`; it takes under
//! a minute.

use bb5_core::controls::Key;
use bb5_core::sim::Sim;
use bb5_core::soc::scene::Picture;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::{frontend, Machine, Stop};
use bb5_fw::Package;

/// The corners of the picture held before the camera: top left, top right, bottom left, bottom right.
const CORNERS: [u32; 4] = [0xff0000, 0x00ff00, 0x0000ff, 0xffff00];

fn wait(m: &mut Machine, tenths: u64) {
    assert_eq!(m.run(CPU_HZ / 10 * tenths), Stop::Budget);
}

fn tap(m: &mut Machine, name: &str) {
    let key = Key::parse(name).unwrap();
    key.set(m, true);
    wait(m, 1);
    key.set(m, false);
    wait(m, 12);
}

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
    let Ok(firmware) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let package = Package::from_zip(&std::fs::read(firmware).unwrap()).unwrap();
    let mut m = Machine::new(package.select(None).unwrap().flash(64 << 20).unwrap().bytes);
    m.soc.simif.sim = Some(Sim::new());
    assert!(m.set_clock(frontend::parse_time("2026-12-25 14:30").unwrap()));
    let rgba: Vec<u8> = (0..80 * 100).flat_map(|i| (CORNERS[i / 80 / 50 * 2 + i % 80 / 40] << 8).to_be_bytes()).collect();
    m.soc.show_camera(Picture::new(80, 100, &rgba));
    frontend::switch_on(&mut m);
    while m.soc.cycles < 46 * CPU_HZ {
        wait(&mut m, 5);
    }

    // The first key only hides the name of the network. Menu, My Stuff, Multimedia.
    tap(&mut m, "end");
    for key in ["select", "down", "left", "select", "down", "down", "select"] {
        tap(&mut m, key);
    }
    assert!(!frontend::Looks::of(&m).camera && !shows_picture(&m));
    tap(&mut m, "select");
    wait(&mut m, 20);
    assert!(frontend::Looks::of(&m).camera, "the camera does not run");
    assert!(shows_picture(&m), "nothing in the viewfinder");

    // The firmware's own JPEG decoder shows the photo it has taken.
    tap(&mut m, "select");
    wait(&mut m, 60);
    assert!(!frontend::Looks::of(&m).camera, "still taking the photo");
    assert!(shows_picture(&m), "the photo is not shown");
}

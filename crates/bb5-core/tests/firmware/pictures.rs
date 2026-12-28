//! Messages with files, in both directions.

use super::*;
use bb5_core::network::{Fate, Text};

/// A PNG of 160x120 dots: red and green, and blue and yellow below.
const PICTURE: &[u8] =
    b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\xa0\x00\x00\x00\x78\x02\x03\x00\x00\x00\x08\
      \xcc\x11\xfc\x00\x00\x00\x0c\x50\x4c\x54\x45\xff\x00\x00\x00\xff\x00\x00\x00\xff\xff\xff\x00\xd6\x02\x8f\x7b\x00\x00\x00\
      \x38\x49\x44\x41\x54\x78\xda\xed\xd6\x31\x11\x00\x30\x08\x04\x41\xc0\x63\x4c\x46\x25\x06\x28\x98\x54\x29\xf6\xca\x9f\x15\
      \xf0\x19\x43\x67\xd8\x2a\x96\x81\x20\x08\x82\x20\x08\x82\xaf\x30\xaf\x6f\x06\x82\x20\x08\x82\x20\xf8\x0b\x6c\xf2\xa4\x02\
      \x43\xbe\x76\x9a\xc7\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";
/// The same colours as the phone shows them.
const COLOURS: [u32; 4] = [0xff0000, 0x00ff00, 0x0000ff, 0xffff00];

fn texts(m: &Machine) -> Vec<Text> {
    m.soc.dsp.network.texts().iter().cloned().collect()
}

#[test]
fn pictures() {
    try_firmware(NEWER);
}

#[test]
fn pictures_with_the_older_firmware() {
    try_firmware(OLDER);
}

fn try_firmware(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("pictures", version);
    frontend::switch_on(&mut m);
    run_to(&mut m, 42);
    let time = frontend::parse_time("2026-12-25 14:30").unwrap();
    m.soc.with_network(|n, _| n.message("Weather", "Dry", vec![(String::new(), PICTURE.to_vec())], time)).unwrap();
    // The phone knows of it, and is saved before it has it.
    run_to(&mut m, 51);
    assert_eq!(texts(&m)[0].fate, Fate::Waiting);
    let saved = m.save();
    let sim = m.soc.simif.sim.take();
    let mut m = Machine::new(flash(version).unwrap());
    m.load(&saved).unwrap();
    m.soc.simif.sim = sim;
    while texts(&m)[0].fate == Fate::Waiting && m.soc.cycles < 90 * CPU_HZ {
        wait(&mut m, 10);
    }
    assert_eq!(texts(&m)[0].fate, Fate::Delivered);
    story.point(&m, "the picture is there");
    wait(&mut m, 40);
    tap(&mut m, "select", 80);
    let panel = &m.soc.lcd.panels[0];
    let share = |colour| panel.pixels.iter().filter(|p| **p == colour).count();
    assert!(COLOURS.iter().all(|c| share(*c) > 4000), "the picture is not on the screen");
    story.point(&m, "it is shown");

    // A new message to 555, with a word and a photo from the phone's camera.
    tap(&mut m, "end", 15);
    tap(&mut m, "end", 15);
    for key in ["select", "up", "select", "select", "select"] {
        tap(&mut m, key, 30);
    }
    for key in ["5", "5", "5", "down", "4", "4"] {
        tap(&mut m, key, 9);
    }
    // The letter counts after a while.
    wait(&mut m, 20);
    tap(&mut m, "down", 19);
    tap(&mut m, "select", 30);
    tap(&mut m, "down", 9);
    for (key, tenths) in [("select", 60), ("select", 60), ("select", 70), ("select", 10)] {
        tap(&mut m, key, tenths);
    }
    while texts(&m).len() < 2 && m.soc.cycles < 180 * CPU_HZ {
        wait(&mut m, 10);
    }
    let texts = texts(&m);
    let sent = texts.get(1).expect("the phone has not sent the message");
    assert_eq!((sent.sent, &sent.who[..], &sent.words[..], sent.files.len()), (true, "555", "H", 1));
    let photo = &sent.files[0];
    assert_eq!(photo.kind, "image/jpeg");
    assert!(photo.data.len() > 4000 && photo.data.starts_with(b"\xff\xd8\xff") && photo.data.ends_with(b"\xff\xd9"));
    story.point(&m, "a photo is sent");
    story.end();
}

/// A tune of our own as a MIDI file: C, E and G again and again, for five seconds.
fn tune() -> Vec<u8> {
    let notes: Vec<u8> = [60, 64, 67].iter().cycle().take(21).flat_map(|n| [0, 0x90, *n, 100, 0x30, 0x80, *n, 0]).chain([0, 0xff, 0x2f, 0]).collect();
    [&b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk"[..], &(notes.len() as u32).to_be_bytes(), &notes].concat()
}

/// How much of a pitch, in Hz, is in a sound.
fn share(sound: &[[i16; 2]], pitch: f64) -> f64 {
    let step = std::f64::consts::TAU * pitch / 48000.0;
    sound.chunks(4800).map(|c| c.iter().enumerate().fold((0.0, 0.0), |(a, b), (i, s)| (a + s[0] as f64 * (step * i as f64).cos(), b + s[0] as f64 * (step * i as f64).sin()))).map(|(a, b)| a * a + b * b).sum()
}

#[test]
fn tunes() {
    try_tune(NEWER);
}

#[test]
fn tunes_with_the_older_firmware() {
    try_tune(OLDER);
}

fn try_tune(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("tunes", version);
    frontend::switch_on(&mut m);
    run_to(&mut m, 42);
    let time = frontend::parse_time("2026-12-25 14:30").unwrap();
    let files = vec![(String::new(), PICTURE.to_vec()), ("My tune.mid".to_string(), tune())];
    m.soc.with_network(|n, _| n.message("5551234", "Listen", files, time)).unwrap();
    while texts(&m)[0].fate == Fate::Waiting && m.soc.cycles < 90 * CPU_HZ {
        wait(&mut m, 10);
    }
    assert_eq!(texts(&m)[0].fate, Fate::Delivered);
    wait(&mut m, 40);
    tap(&mut m, "select", 60);
    let shown = COLOURS.iter().all(|c| m.soc.lcd.panels[0].pixels.iter().filter(|p| *p == c).count() > 4000);
    assert!(shown, "the picture is not on the screen");
    story.sound(&mut m);
    story.point(&m, "it is shown");
    // Play.
    tap(&mut m, "select", 40);
    let sound = story.sound(&mut m);
    // The notes, an octave up, where the phone's sounds are strongest; and others between them.
    let (right, wrong) = ([523.3, 659.3, 784.0].map(|p| share(&sound, p)), [466.2, 587.3, 698.5, 880.0].map(|p| share(&sound, p)));
    assert!(right.iter().all(|r| wrong.iter().all(|w| *r > 5.0 * w)), "other notes: {right:?} {wrong:?}");
    story.point(&m, "it plays");
    story.end();
}

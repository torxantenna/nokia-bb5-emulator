//! Records two tones with the voice recorder of the real firmware and plays the file on the phone.
//! Set BB5_FIRMWARE to the zip and use `--release`; it takes about a minute.

use bb5_core::controls::Key;
use bb5_core::microphone::Clip;
use bb5_core::sim::Sim;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::{Machine, Stop, frontend};
use bb5_fw::Package;
use std::f64::consts::TAU;

const TONES: [f64; 2] = [700.0, 1300.0];
/// Each tone lasts half a second.
const TURN: usize = 24_000;

/// Run with the tones at the microphone.
fn run(m: &mut Machine, clip: &mut Clip, seconds: f64) {
    for _ in 0..(seconds * 100.0).round() as usize {
        assert_eq!(m.run(CPU_HZ / 100), Stop::Budget);
        clip.play(&mut m.soc);
    }
}

fn tap(m: &mut Machine, clip: &mut Clip, name: &str) {
    let key = Key::parse(name).unwrap();
    key.set(m, true);
    run(m, clip, 0.1);
    key.set(m, false);
    run(m, clip, 1.3);
}

/// How strong a tone is in a piece of sound.
fn strength(sound: &[f64], tone: f64) -> f64 {
    let (x, y) = sound.iter().enumerate().fold((0.0, 0.0), |(x, y), (i, v)| {
        let (sin, cos) = (TAU * tone * i as f64 / 48_000.0).sin_cos();
        (x + v * cos, y + v * sin)
    });
    2.0 * x.hypot(y) / sound.len() as f64
}

#[test]
fn records_and_plays_what_the_microphone_hears() {
    let Ok(firmware) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let package = Package::from_zip(&std::fs::read(firmware).unwrap()).unwrap();
    let mut m = Machine::new(package.select(None).unwrap().flash(64 << 20).unwrap().bytes);
    m.soc.simif.sim = Some(Sim::new());
    assert!(m.set_clock(frontend::parse_time("2026-12-25 14:30").unwrap()));
    frontend::switch_on(&mut m);
    let tones = (0..TURN * 40).map(|i| (12_000.0 * (TAU * TONES[i / TURN % 2] * i as f64 / 48_000.0).sin()) as i16);
    let clip = &mut Clip::new(tones.collect());
    run(&mut m, clip, 46.0);
    assert!(!m.soc.recording());

    // The first key only hides the name of the network. Menu, My Stuff, Multimedia, Voice recorder.
    for key in ["end", "select", "down", "left", "select", "down", "down", "select", "down", "down", "down", "select"] {
        tap(&mut m, clip, key);
    }
    run(&mut m, clip, 2.0);
    tap(&mut m, clip, "select");
    assert!(m.soc.recording(), "the voice recorder does not record");
    run(&mut m, clip, 4.0);
    tap(&mut m, clip, "select");
    run(&mut m, clip, 1.0);
    assert!(!m.soc.recording(), "it does not stop");

    // Options, Play last recorded.
    tap(&mut m, clip, "left-soft");
    m.soc.take_sound();
    tap(&mut m, clip, "select");
    run(&mut m, clip, 6.0);
    let sound: Vec<f64> = m.soc.take_sound().iter().map(|s| (s[0] as f64 + s[1] as f64) / 2.0).collect();

    // Which tone each twentieth of a second has, where it has one alone.
    let heard: Vec<Option<usize>> = sound
        .chunks_exact(2400)
        .map(|piece| {
            let [low, high] = TONES.map(|tone| strength(piece, tone));
            match (low > 9000.0, high > 9000.0) {
                (true, false) if high < 500.0 => Some(0),
                (false, true) if low < 500.0 => Some(1),
                _ => None,
            }
        })
        .collect();
    let first = heard.iter().position(Option::is_some).expect("nothing was played");
    let last = heard.iter().rposition(Option::is_some).unwrap();
    assert!(last - first >= 80, "only {} twentieths of a second were played", last - first);
    // Turns of ten pieces; the change can spoil the piece it falls in, and one beside it.
    let mut turns: Vec<(usize, usize)> = vec![];
    for tone in heard[first..=last].iter().flatten() {
        match turns.last_mut() {
            Some((t, count)) if t == tone => *count += 1,
            _ => turns.push((*tone, 1)),
        }
    }
    assert_eq!(turns[0].0, 0, "the beginning is missing");
    for (tone, count) in &turns[1..turns.len() - 1] {
        assert!((8..=10).contains(count), "tone {tone} lasted {count} pieces: {turns:?}");
    }
}

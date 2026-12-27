//! Text messages in both directions.

use super::*;
use bb5_core::network::{Fate, Settings};

fn text(m: &mut Machine, from: &str, words: &str) {
    m.soc.with_network(|n, _| {
        n.text(from, words, frontend::parse_time("2026-12-25 14:30").unwrap()).unwrap();
    });
}

fn fates(m: &Machine) -> Vec<Fate> {
    m.soc.dsp.network.texts().iter().map(|t| t.fate).collect()
}

/// Texts the phone has sent: to whom, and the words.
fn sent(m: &Machine) -> Vec<(&str, &str)> {
    m.soc.dsp.network.texts().iter().filter(|t| t.sent).map(|t| (&t.who[..], &t.words[..])).collect()
}

/// Whether the phone has these words in memory, as it keeps those on its screen.
fn holds(m: &Machine, words: &str) -> bool {
    let wide: Vec<u8> = words.encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.soc.sdram.windows(wide.len()).step_by(2).any(|w| w == wide)
}

#[test]
fn texts() {
    try_firmware(NEWER, true);
}

#[test]
fn texts_with_the_older_firmware() {
    try_firmware(OLDER, false);
}

fn try_firmware(version: &str, without_coverage: bool) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("texts", version);
    // Texts wait until the phone is ready for them. This one takes three parts.
    let long: String = (1..=60).map(|n| format!("№{n} ")).collect();
    text(&mut m, "+15550009876", &long);
    frontend::switch_on(&mut m);
    while fates(&m) == [Fate::Waiting] && m.soc.cycles < 60 * CPU_HZ {
        wait(&mut m, 10);
    }
    assert_eq!(fates(&m), [Fate::Delivered]);
    story.point(&m, "a text has come");
    wait(&mut m, 40);
    // Show it, and reply.
    assert!(!holds(&m, &long));
    tap(&mut m, "select", 5);
    wait(&mut m, 20);
    assert!(holds(&m, &long), "the phone has not joined the parts");
    story.point(&m, "the text is shown");
    tap(&mut m, "select", 5);
    wait(&mut m, 20);
    tap(&mut m, "4", 5);
    wait(&mut m, 10);
    tap(&mut m, "2", 5);
    tap(&mut m, "select", 5);
    wait(&mut m, 40);
    assert_eq!(sent(&m), [("+15550009876", "Ga")]);
    story.point(&m, "the answer is sent");
    if !without_coverage {
        story.end();
        return;
    }

    // Without coverage a text waits in the phone, which tries again after a minute.
    text(&mut m, "Weather", "Dry");
    wait(&mut m, 40);
    m.soc.with_network(|n, _| n.set(Settings { on: false, ..Default::default() }));
    text(&mut m, "5551234", "Later");
    assert_eq!(fates(&m)[2..], [Fate::Delivered, Fate::Waiting]);
    for key in ["end", "end", "select"] {
        tap(&mut m, key, 5);
    }
    wait(&mut m, 5);
    for key in ["up", "select", "select", "select"] {
        tap(&mut m, key, 5);
        wait(&mut m, 5);
    }
    for key in ["5", "5", "5", "down", "2", "select"] {
        tap(&mut m, key, 5);
    }
    wait(&mut m, 40);
    assert_eq!(sent(&m).len(), 1);
    m.soc.with_network(|n, _| n.set(Settings::default()));
    // Which of the two comes first is chance.
    for _ in 0..70 {
        if sent(&m).len() == 1 || fates(&m).contains(&Fate::Waiting) {
            wait(&mut m, 10);
        }
    }
    assert_eq!(sent(&m)[1..], [("555", "A")]);
    assert_eq!(fates(&m), [Fate::Delivered; 5]);
    story.point(&m, "the late texts are there");
    story.end();
}

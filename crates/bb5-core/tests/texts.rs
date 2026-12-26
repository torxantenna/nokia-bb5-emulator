//! Text messages in both directions with the real firmware. Reads the firmware package from
//! `BB5_FIRMWARE`, as `boot.rs` does.

use bb5_core::controls::Key;
use bb5_core::network::{Fate, Settings};
use bb5_core::sim::Sim;
use bb5_core::soc::timer::CPU_HZ;
use bb5_core::{frontend, Machine, Stop};
use bb5_fw::Package;

fn wait(m: &mut Machine, tenths: u64) {
    assert_eq!(m.run(tenths * CPU_HZ / 10), Stop::Budget);
}

fn tap(m: &mut Machine, key: &str) {
    let key = Key::parse(key).unwrap();
    key.set(m, true);
    wait(m, 1);
    key.set(m, false);
    wait(m, 5);
}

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
    try_firmware("03.43", true);
}

/// Whose servers and programs have other object numbers.
#[test]
fn texts_with_the_older_firmware() {
    try_firmware("03.31", false);
}

fn try_firmware(version: &str, without_coverage: bool) {
    let Ok(firmware) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let package = Package::from_zip(&std::fs::read(firmware).unwrap()).unwrap();
    let mut m = Machine::new(package.select(Some(version)).unwrap().flash(64 << 20).unwrap().bytes);
    m.soc.simif.sim = Some(Sim::new());
    assert!(m.set_clock(frontend::parse_time("2026-12-25 14:30").unwrap()));
    // Texts wait until the phone is ready for them. This one takes three parts.
    let long: String = (1..=60).map(|n| format!("№{n} ")).collect();
    text(&mut m, "+15550009876", &long);
    frontend::switch_on(&mut m);
    while fates(&m) == [Fate::Waiting] && m.soc.cycles < 60 * CPU_HZ {
        wait(&mut m, 10);
    }
    assert_eq!(fates(&m), [Fate::Delivered]);
    wait(&mut m, 40);
    // Show it, and reply.
    assert!(!holds(&m, &long));
    tap(&mut m, "select");
    wait(&mut m, 20);
    assert!(holds(&m, &long), "the phone has not joined the parts");
    tap(&mut m, "select");
    wait(&mut m, 20);
    tap(&mut m, "4");
    wait(&mut m, 10);
    tap(&mut m, "2");
    tap(&mut m, "select");
    wait(&mut m, 40);
    assert_eq!(sent(&m), [("+15550009876", "Ga")]);
    if !without_coverage {
        return;
    }

    // Without coverage a text waits in the phone, which tries again after a minute.
    text(&mut m, "Weather", "Dry");
    wait(&mut m, 40);
    m.soc.with_network(|n, _| n.set(Settings { on: false, ..Default::default() }));
    text(&mut m, "5551234", "Later");
    assert_eq!(fates(&m)[2..], [Fate::Delivered, Fate::Waiting]);
    for key in ["end", "end", "select"] {
        tap(&mut m, key);
    }
    wait(&mut m, 5);
    for key in ["up", "select", "select", "select"] {
        tap(&mut m, key);
        wait(&mut m, 5);
    }
    for key in ["5", "5", "5", "down", "2", "select"] {
        tap(&mut m, key);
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
}

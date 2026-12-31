//! Email in both directions, through the operator's centre whose number is on the SIM card.

use super::*;
use bb5_core::network::Fate;

#[test]
fn mail() {
    try_firmware(NEWER);
}

#[test]
fn mail_with_the_older_firmware() {
    try_firmware(OLDER);
}

fn try_firmware(version: &str) {
    let Some(mut m) = new_phone(version) else { return };
    let mut story = Story::new("mail", version);
    let time = frontend::parse_time("2026-12-25 14:30").unwrap();
    m.soc.with_network(|n, _| n.mail("anna@example.com", "Plans (July)", "Hello there", Vec::new(), time)).unwrap();
    frontend::switch_on(&mut m);
    while m.soc.dsp.network.texts()[0].fate == Fate::Waiting && m.soc.cycles < 60 * CPU_HZ {
        wait(&mut m, 10);
    }
    assert_eq!(m.soc.dsp.network.texts()[0].fate, Fate::Delivered);
    wait(&mut m, 40);
    // Show it, and reply. The phone fills in address and subject, and asks for no number.
    tap(&mut m, "select", 5);
    wait(&mut m, 20);
    story.point(&m, "the mail is shown");
    tap(&mut m, "select", 5);
    wait(&mut m, 20);
    tap(&mut m, "4", 5);
    wait(&mut m, 10);
    tap(&mut m, "select", 5);
    wait(&mut m, 40);
    let text = m.soc.dsp.network.texts().back().unwrap();
    assert_eq!((text.sent, &text.who[..], &text.words[..]), (true, "anna@example.com", "RE: Plans [July]\nG"));
    story.point(&m, "the answer is sent");
    story.end();
}

//! Calls in both directions (GSM 04.08, sections 5 and 9.3), one at a time. The other end is whoever
//! uses the emulator; there is no speech.

use super::{cell, Gsm};
use crate::network::Stage;
use crate::soc::timer::CPU_HZ;
use crate::state::state;
use crate::text;

/// Messages about calls. The upper half of the first byte tells calls apart, and who began one.
pub const CALLS: u8 = 0x03;
const THEIRS: u8 = 0x80;
const RINGING: u8 = 0x01;
const PROCEEDING: u8 = 0x02;
const SETUP: u8 = 0x05;
const ANSWERED: u8 = 0x07;
const CONFIRMED: u8 = 0x08;
const EMERGENCY: u8 = 0x0e;
const ANSWER_SEEN: u8 = 0x0f;
const HOLD: u8 = 0x18;
const NO_HOLD: u8 = 0x1a;
const DISCONNECT: u8 = 0x25;
const RELEASED: u8 = 0x2a;
const RELEASE: u8 = 0x2d;
const TONE_STOP: u8 = 0x31;
const TONE_STOPPED: u8 = 0x32;
const ENQUIRY: u8 = 0x34;
const TONE: u8 = 0x35;
const TONE_HEARD: u8 = 0x36;
const STATUS: u8 = 0x3d;
/// Parts of these messages: what the channel is for (speech), who calls, who is called, a digit.
const SPEECH: [u8; 3] = [0x04, 1, 0xa0];
const CALLER: u8 = 0x5c;
const CALLED: u8 = 0x5e;
const DIGIT: u8 = 0x2c;
/// Kinds of number, and one that is not to be shown.
const PLAIN: u8 = 0x81;
const INTERNATIONAL: u8 = 0x91;
const WITHHELD: [u8; 2] = [0x01, 0xa0];
/// Causes, as the user at the other end gives them.
pub const HUNG_UP: u8 = 16;
pub const BUSY: u8 = 17;
const ENQUIRED: u8 = 30;
const NOT_PROVIDED: u8 = 69;

/// Move to a channel for speech: timeslot 3, the same frequency, speech at full rate.
const MOVE: u8 = 0x2e;
const MOVED: u8 = 0x29;
const NOT_MOVED: u8 = 0x2f;

/// How long the network takes to reach the other end, and at most to reach the phone.
const REACH: u64 = CPU_HZ;
const REACH_PHONE: u64 = 20 * CPU_HZ;
/// Time for the phone to end a call in good order.
const GOODBYE: u64 = 5 * CPU_HZ;

#[derive(Default)]
pub struct Call {
    pub stage: Stage,
    pub incoming: bool,
    /// The number at the other end; empty if withheld.
    pub number: String,
    /// The first byte of messages about it to the phone, once the phone knows of it.
    about: Option<u8>,
    /// When it moves on by itself.
    due: Option<u64>,
}
state!(Call { stage, incoming, number, about, due });

fn cause(cause: u8) -> [u8; 3] {
    [2, 0xe0, 0x80 | cause]
}

/// A part of a message by its name.
fn find(message: &[u8], name: u8) -> Option<&[u8]> {
    let mut rest = message.get(2..)?;
    while let &[kind, ref after @ ..] = rest {
        // Some are a single byte.
        if kind & 0x80 != 0 {
            rest = after;
            continue;
        }
        let length = *after.first()? as usize;
        let contents = after.get(1..1 + length)?;
        if kind == name {
            return Some(contents);
        }
        rest = &after[1 + length..];
    }
    None
}

impl Gsm {
    /// A message about calls from the phone.
    pub(super) fn calls(&mut self, message: &[u8], now: u64) {
        let about = message[0] ^ THEIRS;
        let ours = self.call.as_ref().is_some_and(|c| c.about == Some(about));
        match (message[1] & 0x3f, &mut self.call) {
            (SETUP | EMERGENCY, call) => {
                if call.is_some() {
                    return self.say([&[about, RELEASED, 0x08][..], &cause(NOT_PROVIDED)].concat());
                }
                let number = match find(message, CALLED) {
                    Some([kind, digits @ ..]) => text::number(*kind, digits),
                    _ => "an emergency number".into(),
                };
                *call = Some(Call { stage: Stage::Created, number, about: Some(about), ..Default::default() });
                self.say(vec![about, PROCEEDING]);
                self.speech_channel();
            }
            (CONFIRMED, Some(_)) if ours => self.speech_channel(),
            (RINGING, Some(call)) if ours && call.incoming => call.stage = Stage::RingingHere,
            (ANSWERED, Some(call)) if ours && call.incoming => {
                call.stage = Stage::Connected;
                self.say(vec![about, ANSWER_SEEN]);
            }
            (ANSWER_SEEN, Some(call)) if ours => call.stage = Stage::Connected,
            (kind @ (DISCONNECT | RELEASE | RELEASED), call) => {
                if ours {
                    *call = None;
                }
                match kind {
                    DISCONNECT => self.say(vec![about, RELEASE]),
                    RELEASE => self.say(vec![about, RELEASED]),
                    _ => {}
                }
                self.hold(if kind == DISCONNECT { now + GOODBYE } else { now });
            }
            (TONE, Some(_)) if ours => {
                let digit = message.get(3).copied().unwrap_or(0);
                self.say(vec![about, TONE_HEARD, DIGIT, digit]);
            }
            (TONE_STOP, Some(_)) if ours => self.say(vec![about, TONE_STOPPED]),
            (HOLD, _) => self.say([&[about, NO_HOLD][..], &cause(NOT_PROVIDED)].concat()),
            (ENQUIRY, call) => {
                let state = match call.as_ref().filter(|_| ours).map(|c| (c.stage, c.incoming)) {
                    None => 0,
                    Some((Stage::Connected, _)) => 10,
                    Some((Stage::Answered, _)) => 28,
                    Some((Stage::RingingThere, _)) => 4,
                    Some((Stage::RingingHere, _)) => 7,
                    Some((_, true)) => 6,
                    Some((_, false)) => 3,
                };
                self.say([&[about, STATUS][..], &cause(ENQUIRED), &[0xc0 | state]].concat());
            }
            _ => {}
        }
    }

    fn speech_channel(&mut self) {
        let [high, low] = cell::CHANNEL.to_be_bytes();
        self.say(vec![cell::RADIO, MOVE, 0x0b, (cell::COLOUR & 7) << 5 | high, low, 5, 0x63, 1]);
    }

    /// The phone has moved, or has stayed where it was, which does for us.
    pub(super) fn moved(&mut self, kind: u8, now: u64) {
        if let (MOVED | NOT_MOVED, Some(call)) = (kind, &mut self.call) {
            if call.stage == Stage::Created {
                (call.stage, call.due) = (Stage::Proceeding, Some(now + REACH));
            }
        }
    }

    pub(super) fn call_due(&self) -> Option<u64> {
        self.call.as_ref()?.due
    }

    /// A call that waited for something goes on without it.
    pub(super) fn call_step(&mut self, now: u64) {
        let Some(call) = self.call.as_mut().filter(|c| c.due.is_some_and(|due| due <= now)) else { return };
        call.due = None;
        match (call.stage, call.about) {
            (Stage::Proceeding, Some(about)) => {
                call.stage = Stage::RingingThere;
                // The phone makes the tone itself.
                self.say(vec![about, RINGING]);
            }
            // The phone was not reached.
            (Stage::Coming, None) => self.call = None,
            _ => {}
        }
    }

    /// Whether the phone has to be told that it is called.
    pub(super) fn calling(&self) -> bool {
        self.call.as_ref().is_some_and(|c| c.about.is_none())
    }

    /// Tell it, now that it listens.
    pub(super) fn call_phone(&mut self) {
        let Some(call) = self.call.as_mut().filter(|c| c.about.is_none()) else { return };
        (call.about, call.due) = (Some(CALLS), None);
        let kind = if call.number.starts_with('+') { INTERNATIONAL } else { PLAIN };
        let who = if call.number.is_empty() { WITHHELD.to_vec() } else { [&[kind], &text::swapped(&call.number)[..]].concat() };
        self.say([&[CALLS, SETUP][..], &SPEECH, &[CALLER, who.len() as u8], &who].concat());
    }

    /// Call the phone. Nothing happens during another call.
    pub fn ring(&mut self, number: &str, now: u64) {
        if self.call.is_none() {
            self.call = Some(Call { stage: Stage::Coming, incoming: true, number: number.into(), due: Some(now + REACH_PHONE), ..Default::default() });
            self.begin();
        }
    }

    /// The other end takes the phone's call.
    pub fn answer(&mut self) {
        let Some(call) = self.call.as_mut().filter(|c| !c.incoming && c.stage < Stage::Answered) else { return };
        (call.stage, call.due) = (Stage::Answered, None);
        let about = call.about.unwrap_or(CALLS);
        self.say(vec![about, ANSWERED]);
    }

    /// The other end ends the call, or does not take it.
    pub fn end(&mut self, why: u8, now: u64) {
        if let Some(about) = self.call.take().and_then(|c| c.about) {
            self.say([&[about, DISCONNECT][..], &cause(why)].concat());
            self.hold(now + GOODBYE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{cell::page, tests::*, Way};
    use super::*;

    const PLEASE: [u8; 16] = [5, 0x24, 0x71, 3, 0x33, 0x19, 0xa2, 8, 9, 0x10, 0x10, 0x10, 0x32, 0x54, 0x76, 0x98];
    /// As the phone sends it, to 55512.
    const TO: [u8; 19] = [3, 0x45, 4, 6, 0x60, 4, 2, 0, 5, 0x81, 0x5e, 4, 0x81, 0x55, 0x15, 0xf2, 0x15, 1, 1];
    const TO_SPEECH: [u8; 8] = [6, 0x2e, 0x0b, 0x20, 20, 5, 0x63, 1];
    const CLOSE: [u8; 3] = [6, 0x0d, 0];

    fn stage(p: &Phone) -> Stage {
        p.net.call().map_or(Stage::None, |c| c.stage)
    }

    fn dial() -> Phone {
        let mut p = Phone::new();
        p.register();
        p.open(&PLEASE);
        assert_eq!(p.talk(4), [[5, 0x21]]);
        assert_eq!(p.say(&TO), [&[0x83, 2][..], &TO_SPEECH]);
        assert_eq!((stage(&p), &p.net.call().unwrap().number[..]), (Stage::Created, "55512"));
        assert_eq!(p.move_over(), [[0x83, 1]]);
        assert_eq!(stage(&p), Stage::RingingThere);
        p
    }

    #[test]
    fn a_call_from_the_phone() {
        let mut p = dial();
        p.net.answer();
        assert_eq!(p.talk(4), [[0x83, 7]]);
        p.say(&[3, 0x0f]);
        assert_eq!(stage(&p), Stage::Connected);
        // A key, a question, holding, and a second call.
        assert_eq!(p.say(&[3, 0x75, 0x2c, 0x37]), [[0x83, 0x36, 0x2c, 0x37]]);
        assert_eq!(p.say(&[3, 0x34]), [[0x83, 0x3d, 2, 0xe0, 0x9e, 0xca]]);
        assert_eq!(p.say(&[3, 0x18]), [[0x83, 0x1a, 2, 0xe0, 0xc5]]);
        assert_eq!(p.say(&[&[0x13], &TO[1..]].concat()), [[0x93, 0x2a, 8, 2, 0xe0, 0xc5]]);
        assert_eq!(p.say(&[0x13, 0x2a]), Vec::<Vec<u8>>::new());
        assert_eq!(stage(&p), Stage::Connected);
        // The phone hangs up.
        assert_eq!(p.say(&[3, 0x65, 2, 0xe0, 0x90]), [[0x83, 0x2d]]);
        assert_eq!(stage(&p), Stage::None);
        assert_eq!(p.say(&[3, 0x2a]), [CLOSE]);
    }

    #[test]
    fn busy_or_gone() {
        let mut p = dial();
        // Saved in between.
        use crate::state::{read, State};
        let mut saved = Vec::new();
        p.net.save(&mut saved);
        p.net = read(&mut &saved[..]).unwrap();
        p.net.end(BUSY, p.now);
        assert_eq!((p.talk(4), stage(&p)), (vec![vec![0x83, 0x25, 2, 0xe0, 0x91]], Stage::None));
        assert_eq!(p.say(&[3, 0x2d]), [&[0x83, 0x2a][..], &CLOSE]);
        let mut p = dial();
        p.net.lost();
        assert_eq!(stage(&p), Stage::None);
    }

    #[test]
    fn a_call_to_the_phone() {
        for (number, who) in [("+1555", &[0x5c, 3, 0x91, 0x51, 0x55][..]), ("", &[0x5c, 2, 1, 0xa0])] {
            let mut p = Phone::new();
            p.register();
            p.net.ring(number, p.now);
            p.net.ring("1", p.now);
            assert_ne!(p.net.common(200, p.now), page(&[]));
            p.open(&[&[6, 0x27, 0, 3, 0x33, 0x19, 0xa2, 8][..], &CARD].concat());
            assert_eq!(p.talk(6), [[&[3, 5, 4, 1, 0xa0][..], who].concat()]);
            assert_eq!(p.say(&[0x83, 8]), [TO_SPEECH]);
            assert!(p.move_over().is_empty());
            p.say(&[0x83, 0x41]);
            assert_eq!((stage(&p), &p.net.call().unwrap().number[..]), (Stage::RingingHere, number));
            assert_eq!(p.say(&[0x83, 7]), [[3, 0x0f]]);
            assert_eq!(stage(&p), Stage::Connected);
            p.net.end(HUNG_UP, p.now);
            assert_eq!(p.talk(4), [[3, 0x25, 2, 0xe0, 0x90]]);
            assert_eq!(p.say(&[0x83, 0x2d]), [&[3, 0x2a][..], &CLOSE]);
        }
    }

    #[test]
    fn a_phone_that_does_not_answer_is_given_up() {
        let mut p = Phone::new();
        p.register();
        p.net.ring("1", p.now);
        p.net.common(200, p.now);
        assert_eq!(p.net.due(), Some(p.now + REACH_PHONE));
        p.net.step(p.now + REACH_PHONE);
        assert_eq!((stage(&p), p.net.common(300, p.now)), (Stage::None, page(&[])));
    }

    #[test]
    fn broken_messages_are_harmless() {
        for kind in 0..=255 {
            for length in 0..TO.len() {
                let mut p = dial();
                p.main.send(&[&[3, kind], &TO[2..]].concat()[..length.max(1)], 20);
                p.net.up(Way::Fast, &cell::filled(&p.main.out[0]), p.now);
            }
        }
        assert_eq!(find(&[3, 5, 0x5e, 9, 1], CALLED), None);
    }
}

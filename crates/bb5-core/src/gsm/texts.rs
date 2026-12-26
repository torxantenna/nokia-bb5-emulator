//! Text messages between the phone and the message centre (GSM 04.11), on the link for texts. What is in
//! them is the business of `crate::text`.

use super::Gsm;
use crate::soc::timer::CPU_HZ;
use crate::state::state;
use std::collections::VecDeque;

/// Messages about texts, and their kinds. The upper half of the first byte is as for calls.
pub const TEXTS: u8 = 0x09;
const THEIRS: u8 = 0x80;
const CARRY: u8 = 0x01;
const SEEN: u8 = 0x04;
const FAILED: u8 = 0x10;
/// What is carried: a text from the phone, one for it, accepted by it, accepted by us, refused by it,
/// and that it has room again.
const FROM_PHONE: u8 = 0;
const TO_PHONE: u8 = 1;
const PHONE_ACCEPTS: u8 = 2;
const WE_ACCEPT: u8 = 3;
const PHONE_REFUSES: u8 = 4;
const ROOM_AGAIN: u8 = 6;
/// Why the phone refuses a text: it has no room, or is still starting.
const NO_ROOM: u8 = 22;
/// The message centre on our SIM card, +15550100000.
const CENTRE: [u8; 8] = [7, 0x91, 0x51, 0x55, 0x10, 0, 0, 0xf0];
/// How long the phone gets to take a text, and how often it gets it.
const PATIENCE: u64 = 30 * CPU_HZ;
const TRIES: u8 = 2;
/// Time for the phone to go on with the next part of a text of its own.
const PAUSE: u64 = CPU_HZ / 2;

#[derive(Default)]
pub struct Texts {
    /// For the phone, with a number to tell its text by.
    waiting: VecDeque<(u32, Vec<u8>)>,
    /// How often the first was sent, and until when it has time if it is on its way.
    tries: u8,
    sent: Option<u64>,
    /// Not before then.
    pause: u64,
    /// Counts what is carried.
    count: u8,
    /// Texts from the phone.
    pub arrived: Vec<Vec<u8>>,
    /// What became of those for the phone.
    pub settled: Vec<(u32, bool)>,
}
state!(Texts { waiting, tries, sent, pause, count, arrived, settled });

impl Texts {
    pub(super) fn restarted(&self) -> Texts {
        Texts { waiting: self.waiting.clone(), ..Default::default() }
    }

    pub(super) fn on_its_way(&self) -> bool {
        self.sent.is_some()
    }
}

impl Gsm {
    /// Send the phone a text, or a part of one, once it is there.
    pub fn text(&mut self, number: u32, text: Vec<u8>) {
        self.texts.waiting.push_back((number, text));
        self.begin();
    }

    pub(super) fn texts_wait(&self) -> bool {
        !self.texts.waiting.is_empty() && self.texts.sent.is_none() && self.now >= self.texts.pause
    }

    pub(super) fn texts_due(&self) -> Option<u64> {
        self.texts.sent
    }

    pub(super) fn send_text(&mut self) {
        if !self.texts_wait() {
            return;
        }
        let t = &mut self.texts;
        (t.tries, t.sent, t.count) = (t.tries + 1, Some(self.now + PATIENCE), t.count.wrapping_add(1));
        let text = &t.waiting[0].1;
        let carried = [&[TO_PHONE, t.count][..], &CENTRE, &[0, text.len() as u8], text].concat();
        self.say_short([&[TEXTS, CARRY, carried.len() as u8][..], &carried].concat());
    }

    /// The phone has not taken the text, or not in time.
    pub(super) fn text_failed(&mut self, now: u64) {
        let t = &mut self.texts;
        if t.sent.take().is_none() {
            return;
        }
        t.pause = now + PATIENCE;
        if t.tries >= TRIES {
            let number = t.waiting[0].0;
            t.waiting.retain(|(n, _)| *n != number);
            t.settled.push((number, false));
            t.tries = 0;
            t.pause = now;
        }
    }

    pub(super) fn texts_step(&mut self, now: u64) {
        if self.texts.sent.is_some_and(|until| until <= now) {
            self.text_failed(now);
        }
    }

    /// A message about texts from the phone.
    pub(super) fn texts(&mut self, message: &[u8], now: u64) {
        let (about, contents) = (message[0] ^ THEIRS, message.get(3..).unwrap_or_default());
        match (message[1], contents) {
            (CARRY, &[FROM_PHONE, count, ref rest @ ..]) => {
                self.say_short(vec![about, SEEN]);
                self.hold(now + PATIENCE);
                // Two addresses, of which the phone's is empty, and the text.
                let after = |rest: &[u8]| rest.get(1 + *rest.first()? as usize..).map(<[u8]>::to_vec);
                let text = after(rest).and_then(|r| after(&r)).and_then(|r| r.get(1..1 + *r.first()? as usize).map(<[u8]>::to_vec));
                self.texts.arrived.extend(text);
                self.say_short(vec![about, CARRY, 2, WE_ACCEPT, count]);
            }
            (CARRY, &[kind @ (PHONE_ACCEPTS | PHONE_REFUSES), count, ..]) => {
                self.say_short(vec![about, SEEN]);
                if self.texts.sent.is_none() || count != self.texts.count {
                    return;
                }
                if kind == PHONE_REFUSES {
                    if contents.get(3) == Some(&NO_ROOM) {
                        // Not the text's fault. The phone says when it is worth trying again.
                        self.texts.tries = 0;
                    }
                    return self.text_failed(now);
                }
                let t = &mut self.texts;
                (t.sent, t.tries) = (None, 0);
                if let Some((number, _)) = t.waiting.pop_front().filter(|(n, _)| t.waiting.front().is_none_or(|(next, _)| next != n)) {
                    t.settled.push((number, true));
                }
                self.send_text();
            }
            (CARRY, &[ROOM_AGAIN, count, ..]) => {
                self.say_short(vec![about, SEEN]);
                self.say_short(vec![about, CARRY, 2, WE_ACCEPT, count]);
                self.texts.pause = now;
                self.send_text();
            }
            // The phone knows that its text was accepted.
            (SEEN, _) if !self.texts.on_its_way() => self.hold(now + PAUSE),
            (FAILED, _) if about == TEXTS => self.text_failed(now),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{link::phone::End, tests::*, Way};
    use super::*;

    const PAGED: [u8; 16] = [6, 0x27, 7, 3, 0x33, 0x19, 0xa2, 8, 9, 0x10, 0x10, 0x10, 0x32, 0x54, 0x76, 0x98];

    /// A phone that listens to the link for texts too.
    struct Texting {
        p: Phone,
        short: End,
    }

    impl Texting {
        /// A phone that was called for a text.
        fn new(texts: &[(u32, &[u8])]) -> Texting {
            let mut p = Phone::new();
            p.register();
            texts.iter().for_each(|(n, t)| p.net.text(*n, t.to_vec()));
            assert_ne!(p.net.common(200, p.now)[4], 1, "the phone is called");
            p.open(&PAGED);
            Texting { p, short: End::new(3) }
        }

        fn talk(&mut self) -> Vec<Vec<u8>> {
            for _ in 0..40 {
                for out in [&mut self.p.main.out, &mut self.short.out] {
                    if let Some(f) = out.pop_front() {
                        self.p.net.up(Way::Small, &super::super::cell::filled(&f), self.p.now);
                    }
                }
                let block = self.p.net.down(Way::Small, self.p.now).unwrap();
                if block[0] >> 2 == 3 { &mut self.short } else { &mut self.p.main }.take(&block);
                self.p.now += CPU_HZ / 20;
                self.p.net.step(self.p.now);
            }
            std::mem::take(&mut self.short.got)
        }

        fn say(&mut self, message: &[u8]) -> Vec<Vec<u8>> {
            self.short.send(message, 20);
            self.talk()
        }
    }

    fn carried(count: u8, text: &[u8]) -> Vec<u8> {
        [&[9, 1, 12 + text.len() as u8, 1, count], &CENTRE[..], &[0, text.len() as u8], text].concat()
    }

    #[test]
    fn to_the_phone() {
        let long = [5; 150];
        let mut t = Texting::new(&[(7, &long), (7, &[6]), (8, &[1, 2, 3])]);
        assert_eq!(t.talk(), [carried(1, &long)]);
        assert_eq!(t.say(&[0x89, 4]), Vec::<Vec<u8>>::new());
        assert_eq!(t.say(&[0x89, 1, 2, 2, 1]), [vec![9, 4], carried(2, &[6])]);
        assert!(t.p.net.texts.settled.is_empty());
        // Saved in between.
        use crate::state::{read, State};
        let mut saved = Vec::new();
        t.p.net.save(&mut saved);
        t.p.net = read(&mut &saved[..]).unwrap();
        assert_eq!(t.say(&[0x89, 1, 2, 2, 2]), [vec![9, 4], carried(3, &[1, 2, 3])]);
        assert_eq!(t.p.net.texts.settled, [(7, true)]);
        // Said twice, it counts once.
        t.say(&[0x89, 1, 2, 2, 3]);
        t.say(&[0x89, 1, 2, 2, 3]);
        assert_eq!(t.p.net.texts.settled, [(7, true), (8, true)]);
        assert_eq!(t.p.main.got, [[6, 0x0d, 0]]);
    }

    #[test]
    fn refused_or_not_answered() {
        let mut t = Texting::new(&[(7, &[5]), (7, &[6]), (8, &[1])]);
        assert_eq!(t.talk(), [carried(1, &[5])]);
        assert_eq!(t.say(&[0x89, 1, 4, 4, 1, 1, 111]), [[9, 4]]);
        // It waits, and the phone is called for it again.
        t.p.main.close();
        t.talk();
        assert_eq!(t.p.net.common(300, t.p.now), super::super::cell::page(&[]));
        t.p.now += PATIENCE;
        t.p.net.step(t.p.now);
        assert_ne!(t.p.net.common(310, t.p.now)[4], 1);
        t.p.open(&PAGED);
        t.short = End::new(3);
        assert_eq!(t.talk(), [carried(2, &[5])]);
        t.p.now += PATIENCE;
        t.p.net.step(t.p.now);
        assert_eq!((&t.p.net.texts.settled[..], t.p.net.texts.waiting.len()), (&[(7, false)][..], 1));
        assert_eq!(t.p.net.restarted().texts.waiting.len(), 1);
    }

    #[test]
    fn a_phone_without_room() {
        let mut t = Texting::new(&[(7, &[5])]);
        t.talk();
        t.say(&[0x89, 1, 4, 4, 1, 1, NO_ROOM]);
        assert_eq!(t.p.net.texts.tries, 0);
        // Later it has room.
        t.p.main.close();
        t.talk();
        t.p.open(&[&[5, 0x24, 0x74], &PAGED[3..]].concat());
        t.short = End::new(3);
        t.short.open(&[]);
        assert_eq!(t.say(&[0x39, 1, 2, 6, 9]), [vec![0xb9, 4], vec![0xb9, 1, 2, 3, 9], carried(2, &[5])]);
    }

    #[test]
    fn from_the_phone() {
        let mut p = Phone::new();
        p.register();
        p.open(&[&[5, 0x24, 0x74], &PAGED[3..]].concat());
        let mut t = Texting { p, short: End::new(3) };
        t.short.open(&[]);
        t.talk();
        let text = [1, 9, 3, 0x81, 0x55, 0xf5, 0, 0, 1, 0x41];
        let whole = [&[0x39, 1, 21, 0, 5, 0, 7, 0x91, 0x51, 0x55, 0x10, 0, 0, 0xf0, 10][..], &text].concat();
        assert_eq!(t.say(&whole), [&[0xb9, 4][..], &[0xb9, 1, 2, 3, 5]]);
        assert_eq!(t.p.net.texts.arrived, [text]);
        assert!(t.p.main.got.iter().all(|m| *m != [6, 0x0d, 0]), "more may come");
        t.say(&[0x39, 4]);
        t.talk();
        assert_eq!(t.p.main.got.last().unwrap(), &[6, 0x0d, 0]);
        // Broken ones.
        for length in 1..whole.len() {
            for value in [0, 1, 0x7f, 0xff] {
                let mut broken = whole[..length].to_vec();
                t.p.net.hear(&broken, 0);
                *broken.last_mut().unwrap() = value;
                t.p.net.hear(&broken, 0);
            }
        }
    }
}

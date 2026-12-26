//! Layer 2 between a phone and its base station (LAPDm, GSM 04.06), as the base station does it:
//! messages go over in numbered pieces, one at a time, and again until the phone confirms them.

use crate::soc::timer::CPU_HZ;
use crate::state::{numbered, state};
use std::collections::VecDeque;

/// Frames with a number of their own; the others count from `INFORMATION` or `READY`.
const ASK: u8 = 0x2f;
const CONFIRM: u8 = 0x63;
const END: u8 = 0x43;
const NOTHING_HERE: u8 = 0x0f;
const UNNUMBERED: u8 = 0x03;
/// "Answer at once", and the answer to that.
const POLL: u8 = 0x10;
/// How long a frame may stay without an answer, and how often it is sent.
const PATIENCE: u64 = CPU_HZ * 3 / 2;
const TRIES: u8 = 6;
/// Longest message, in bytes.
const LONGEST: usize = 251;

numbered!(Phase { Down, Asking, Up });

/// What a frame from the phone has brought.
#[derive(Debug, PartialEq, Eq)]
pub enum News {
    Nothing,
    /// The phone has opened the link, with its first message if any.
    Opened(Vec<u8>),
    Message(Vec<u8>),
    Closed,
}

/// One link: the main one for calls (number 0), or the one for texts (number 3).
#[derive(Default)]
pub struct Link {
    number: u8,
    phase: Phase,
    /// Number of the piece on its way or next, and of the piece the phone sends next.
    ours: u8,
    theirs: u8,
    /// Messages for the phone, and how much of the first has been confirmed.
    queue: VecDeque<Vec<u8>>,
    done: usize,
    /// When the frame on its way was sent, and how often.
    sent: Option<u64>,
    tries: u8,
    /// An answer to be sent: control byte and contents.
    answer: Option<(u8, Vec<u8>)>,
    /// A message from the phone of which pieces are missing.
    partial: Vec<u8>,
    /// What the phone opened the link with.
    opening: Vec<u8>,
    /// The phone has stopped answering.
    pub lost: bool,
}
state!(Link { number, phase, ours, theirs, queue, done, sent, tries, answer, partial, opening, lost });

/// A frame for the phone.
fn frame(number: u8, command: bool, control: u8, more: bool, data: &[u8]) -> Vec<u8> {
    [&[number << 2 | (command as u8) << 1 | 1, control, (data.len() as u8) << 2 | (more as u8) << 1 | 1], data].concat()
}

/// What is sent when there is nothing to send.
pub fn idle() -> Vec<u8> {
    frame(0, true, UNNUMBERED, false, &[])
}

/// A message that is sent once, without a link.
pub fn unnumbered(message: &[u8]) -> Vec<u8> {
    frame(0, true, UNNUMBERED, false, message)
}

impl Link {
    pub fn new(number: u8) -> Link {
        Link { number, ..Default::default() }
    }

    pub fn send(&mut self, message: Vec<u8>) {
        self.queue.push_back(message);
    }

    /// Nothing is on its way, nor waits.
    pub fn quiet(&self) -> bool {
        self.queue.is_empty() && self.answer.is_none()
    }

    /// The next frame for the phone, with at most `room` bytes of a message.
    pub fn next(&mut self, now: u64, room: usize) -> Option<Vec<u8>> {
        if self.sent.is_some_and(|at| now >= at + PATIENCE) {
            self.sent = None;
            if self.tries >= TRIES {
                self.lost = true;
            }
        }
        let free = self.sent.is_none() && !self.lost && !self.queue.is_empty();
        // A piece confirms what has come as well as an answer would.
        let ready = 1 | self.theirs << 5;
        if self.answer.as_ref().is_some_and(|(control, _)| !(free && self.phase == Phase::Up && *control == ready)) {
            let (control, data) = self.answer.take()?;
            return Some(frame(self.number, false, control, false, &data));
        }
        self.answer = None;
        if !free {
            return None;
        }
        let poll = if self.tries > 0 { POLL } else { 0 };
        let out = match self.phase {
            Phase::Up => {
                let rest = &self.queue[0][self.done..];
                let piece = &rest[..rest.len().min(room)];
                frame(self.number, true, self.theirs << 5 | poll | self.ours << 1, piece.len() < rest.len(), piece)
            }
            // The main link is the phone's to open.
            _ if self.number == 0 => return None,
            _ => {
                self.phase = Phase::Asking;
                frame(self.number, true, ASK | POLL, false, &[])
            }
        };
        (self.sent, self.tries) = (Some(now), self.tries + 1);
        Some(out)
    }

    fn open(&mut self) {
        (self.phase, self.ours, self.theirs, self.done) = (Phase::Up, 0, 0, 0);
        (self.sent, self.tries, self.lost) = (None, 0, false);
        self.partial.clear();
    }

    /// The phone expects piece number `next`.
    fn confirmed(&mut self, next: u8, room: usize) {
        if self.sent.is_none() && self.tries == 0 || next != (self.ours + 1) & 7 {
            return;
        }
        (self.ours, self.sent, self.tries) = (next, None, 0);
        self.done += room;
        if self.queue.front().is_none_or(|m| self.done >= m.len()) {
            self.queue.pop_front();
            self.done = 0;
        }
    }

    /// Take a frame from the phone. `room` is that of the frames for it.
    pub fn receive(&mut self, bytes: &[u8], room: usize) -> News {
        let &[_, control, length, ref data @ ..] = bytes else { return News::Nothing };
        let data = &data[..data.len().min(length as usize >> 2)];
        let poll = control & POLL;
        if control & 3 == 3 {
            match control & !POLL {
                ASK => {
                    // Asked again, the answer was lost, or the phone is new on the channel.
                    let again = self.phase == Phase::Up && self.theirs == 0 && !data.is_empty() && self.opening == data;
                    if !again {
                        self.open();
                        self.opening = data.to_vec();
                    }
                    self.answer = Some((CONFIRM | poll, data.to_vec()));
                    if !again {
                        return News::Opened(data.to_vec());
                    }
                }
                CONFIRM if self.phase == Phase::Asking => self.open(),
                END => {
                    let was = std::mem::take(&mut self.phase);
                    (self.sent, self.tries, self.done) = (None, 0, 0);
                    self.queue.clear();
                    self.answer = Some((if was == Phase::Up { CONFIRM } else { NOTHING_HERE } | poll, Vec::new()));
                    if was == Phase::Up {
                        return News::Closed;
                    }
                }
                NOTHING_HERE if self.phase == Phase::Asking => self.lost = true,
                _ => {}
            }
            return News::Nothing;
        }
        if self.phase != Phase::Up {
            return News::Nothing;
        }
        self.confirmed(control >> 5, room);
        if control & 1 == 1 {
            // Ready, or not, or a piece is missing: then it is sent again at once.
            if control & 0x0f == 0x09 {
                self.sent = None;
            }
            if poll != 0 && bytes[0] & 2 == 0 {
                self.answer = Some((self.theirs << 5 | POLL | 1, Vec::new()));
            }
            return News::Nothing;
        }
        let expected = control >> 1 & 7 == self.theirs;
        if expected {
            self.theirs = (self.theirs + 1) & 7;
            self.partial.extend(data);
        }
        self.answer = Some((self.theirs << 5 | poll | 1, Vec::new()));
        if expected && length & 2 == 0 && self.partial.len() <= LONGEST {
            return News::Message(std::mem::take(&mut self.partial));
        }
        if self.partial.len() > LONGEST {
            self.partial.clear();
        }
        News::Nothing
    }
}

/// The other end of a link, as a phone has it.
#[cfg(test)]
pub mod phone {
    #[derive(Default)]
    pub struct End {
        pub number: u8,
        pub ours: u8,
        pub theirs: u8,
        pub partial: Vec<u8>,
        /// Messages that have come.
        pub got: Vec<Vec<u8>>,
        /// Frames to be sent.
        pub out: std::collections::VecDeque<Vec<u8>>,
    }

    impl End {
        pub fn new(number: u8) -> End {
            End { number, ..Default::default() }
        }

        pub fn open(&mut self, message: &[u8]) {
            (self.ours, self.theirs) = (0, 0);
            self.out.push_back([&[self.number << 2 | 1, 0x3f, (message.len() as u8) << 2 | 1], message].concat());
        }

        pub fn close(&mut self) {
            self.out.push_back(vec![self.number << 2 | 1, 0x53, 1]);
        }

        pub fn send(&mut self, message: &[u8], room: usize) {
            let pieces = message.chunks(room).count();
            for (i, piece) in message.chunks(room).enumerate() {
                let more = (i + 1 < pieces) as u8;
                self.out.push_back([&[self.number << 2 | 1, self.theirs << 5 | self.ours << 1, (piece.len() as u8) << 2 | more << 1 | 1], piece].concat());
                self.ours = (self.ours + 1) & 7;
            }
        }

        /// Take a frame from the network.
        pub fn take(&mut self, f: &[u8]) {
            assert_eq!(f[0] >> 2, self.number);
            let data = &f[3..3 + (f[2] >> 2) as usize];
            match f[1] {
                c if c & 1 == 0 => {
                    if c >> 1 & 7 == self.theirs {
                        self.theirs = (self.theirs + 1) & 7;
                        self.partial.extend(data);
                        if f[2] & 2 == 0 {
                            self.got.push(std::mem::take(&mut self.partial));
                        }
                    }
                    self.out.push_back(vec![self.number << 2 | 3, self.theirs << 5 | 1, 1]);
                }
                0x3f => {
                    (self.ours, self.theirs) = (0, 0);
                    self.out.push_back(vec![self.number << 2 | 3, 0x73, 1]);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::phone::End;
    use super::*;

    const ROOM: usize = 20;

    /// Let both sides talk for a while; every frame whose turn `lose` names gets lost.
    fn talk(link: &mut Link, phone: &mut End, start: u64, lose: impl Fn(usize) -> bool) -> Vec<Vec<u8>> {
        let (mut got, mut turn) = (Vec::new(), 0);
        for i in 0..100 {
            let now = start + i * CPU_HZ / 4;
            if let Some(f) = link.next(now, ROOM) {
                assert!(f.len() <= 3 + ROOM);
                turn += 1;
                if !lose(turn) {
                    phone.take(&f);
                }
            }
            if let Some(f) = phone.out.pop_front() {
                turn += 1;
                if !lose(turn) {
                    match link.receive(&f, ROOM) {
                        News::Message(m) | News::Opened(m) => got.push(m),
                        _ => {}
                    }
                }
            }
        }
        got
    }

    #[test]
    fn long_messages_both_ways() {
        let (mut link, mut phone) = (Link::new(0), End::new(0));
        let long: Vec<u8> = (0..200).collect();
        link.send(long.clone());
        assert_eq!(link.next(0, ROOM), None, "the phone opens the main link");
        phone.open(&[6, 0x27, 7]);
        let got = talk(&mut link, &mut phone, 0, |_| false);
        assert_eq!((got, &phone.got[..]), (vec![vec![6, 0x27, 7]], &[long.clone()][..]));
        phone.send(&long[..77], ROOM);
        link.send(vec![1; 20]);
        link.send(vec![2; 21]);
        assert_eq!(talk(&mut link, &mut phone, 0, |_| false), [&long[..77]]);
        assert_eq!(phone.got[1..], [vec![1; 20], vec![2; 21]]);
        assert!(link.quiet() && !link.lost);
    }

    #[test]
    fn lost_frames_come_again() {
        for which in 3..14 {
            let (mut link, mut phone) = (Link::new(3), End::new(3));
            let messages = [(0..90).collect::<Vec<u8>>(), vec![7; 3]];
            messages.iter().for_each(|m| link.send(m.clone()));
            talk(&mut link, &mut phone, 0, |turn| turn % which == 1);
            assert_eq!(phone.got, messages, "one of {which} lost");
        }
        let mut link = Link::new(3);
        link.send(vec![1]);
        let frames: Vec<_> = (0..20).filter_map(|i| link.next(i * PATIENCE, ROOM)).collect();
        assert_eq!((frames.len(), link.lost), (TRIES as usize, true));
    }

    #[test]
    fn an_opening_said_twice_counts_once() {
        let mut link = Link::new(0);
        let ask = [1, 0x3f, 0x0d, 5, 0x24, 1, 0x2b];
        assert_eq!(link.receive(&ask, ROOM), News::Opened(vec![5, 0x24, 1]));
        assert_eq!(link.receive(&ask, ROOM), News::Nothing);
        assert_eq!(link.next(0, ROOM), Some(vec![1, 0x73, 0x0d, 5, 0x24, 1]));
        assert_eq!(link.receive(&[1, 0x53, 1], ROOM), News::Closed);
        assert_eq!(link.next(0, ROOM), Some(vec![1, 0x73, 1]));
        assert_eq!(link.receive(&[1, 0x53, 1], ROOM), News::Nothing);
        assert_eq!(link.next(0, ROOM), Some(vec![1, 0x1f, 1]));
    }

    #[test]
    fn broken_frames_are_harmless() {
        for control in 0..=255 {
            for length in [0, 1, 3, 0x51, 0x53, 0xff] {
                let mut link = Link::new(0);
                link.receive(&[1, 0x3f, 1], ROOM);
                link.send(vec![1; 50]);
                for i in 0..40 {
                    link.next(i * CPU_HZ, ROOM);
                    link.receive(&[1, control, length, 1, 2, 3], ROOM);
                    link.receive(&[1, control], ROOM);
                }
            }
        }
    }
}

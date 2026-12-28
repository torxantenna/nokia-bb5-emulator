//! Frames in radio blocks and back, with numbers, confirmation and repetition (GSM 04.60, "RLC/MAC"). The
//! phone has one timeslot, and moves data in one direction at a time.

use crate::gsm::bits::{put, Bits};
use crate::gsm::Block;
use crate::state::state;
use std::collections::{BTreeMap, VecDeque};

/// Room in a block with the least protection (CS-4), after its head.
const ROOM: usize = 50;
const HEAD: usize = 3;
/// Blocks that may be on their way without confirmation. Numbers go up to 127.
const WINDOW: u32 = 64;
const NUMBERS: u32 = 128;
/// The network confirms after so many blocks, and asks the phone to do so.
const CONFIRM: u32 = 16;
/// Block periods within which an answer must have come.
const ANSWER: u32 = 10;
/// Block periods without a sign of the phone until a transfer is given up: ten seconds.
const PATIENCE: u32 = 500;

/// Kinds of control block, from the phone and to it.
const CONTROL_ACK: u32 = 0x01;
const DOWN_ACK: u32 = 0x02;
const UP_ACK: u32 = 0x09;

/// From the phone.
#[derive(Default)]
struct Up {
    /// The first block still missing, counted without going round.
    next: u32,
    /// Those after it that came already.
    early: BTreeMap<u32, Vec<u8>>,
    last: Option<u32>,
    /// What there is of a frame.
    frame: Vec<u8>,
    /// Blocks since we last confirmed.
    since: u32,
    /// Until when the phone gets to answer that it knows we have everything.
    answer: Option<u32>,
    silence: u32,
}
state!(Up { next, early, last, frame, since, answer, silence });

#[derive(Default)]
struct Sent {
    bytes: Vec<u8>,
    arrived: bool,
    /// It has to be sent once more.
    again: bool,
}
state!(Sent { bytes, arrived, again });

/// To the phone.
#[derive(Default)]
struct Down {
    /// The rest of the frame being cut into blocks.
    frame: Vec<u8>,
    /// Number of the first block of `sent`, which are those not confirmed and all after them.
    first: u32,
    sent: VecDeque<Sent>,
    complete: bool,
    begun: bool,
    since: u32,
    answer: Option<u32>,
    silence: u32,
}
state!(Down { frame, first, sent, complete, begun, since, answer, silence });

#[derive(Default)]
pub struct Blocks {
    /// The phone listens to the packet channel.
    here: bool,
    /// The phone may send, as it asked to.
    granted: bool,
    /// What the phone calls itself.
    pub name: Option<u32>,
    up: Option<Up>,
    down: Option<Down>,
    /// Frames for the phone.
    queue: VecDeque<Vec<u8>>,
}
state!(Blocks { here, granted, name, up, down, queue });

/// What passes in a block period.
#[derive(Default, Debug, PartialEq)]
pub struct Period {
    pub control: Option<Block>,
    pub data: Option<Vec<u8>>,
    /// A transfer to the phone begins.
    pub begins: bool,
    /// The phone may send a block.
    pub wanted: bool,
}

/// The number near this one that a phone means by its last seven bits.
fn whole(near: u32, number: u32) -> Option<u32> {
    let ahead = (number.wrapping_sub(near)) % NUMBERS;
    if ahead < NUMBERS / 2 { Some(near + ahead) } else { (near + ahead).checked_sub(NUMBERS) }
}

impl Blocks {
    /// The phone may send, on the packet channel that it is about to get.
    pub fn grant(&mut self) {
        self.granted = true;
    }

    /// There is something for a phone that does not listen to the packet channel.
    pub fn waiting(&self) -> Option<u32> {
        self.name.filter(|_| !self.here && !self.queue.is_empty())
    }

    /// Something is on its way to the phone.
    pub fn busy(&self) -> bool {
        self.down.is_some() || !self.queue.is_empty()
    }

    pub fn send(&mut self, frame: Vec<u8>) {
        self.queue.push_back(frame);
    }

    /// The phone comes to the packet channel or leaves it.
    pub fn tuned(&mut self, here: bool) {
        if here == self.here {
            return;
        }
        self.here = here;
        (self.up, self.down) = (None, None);
        if here && std::mem::take(&mut self.granted) {
            self.up = Some(Up::default());
        } else if here {
            self.down = Some(Down::default());
        }
    }

    pub fn period(&mut self) -> Period {
        let mut out = Period::default();
        if let Some(up) = &mut self.up {
            up.silence += 1;
            let done = up.last.is_some_and(|last| up.next > last);
            if done {
                up.answer = up.answer.and_then(|n| n.checked_sub(1));
                if up.answer.is_none() {
                    up.answer = Some(ANSWER);
                    out.control = Some(up.confirm(self.name));
                }
            } else {
                if up.since >= CONFIRM || up.last.is_some() && up.silence > 2 {
                    out.control = Some(up.confirm(self.name));
                }
                out.wanted = true;
            }
            if up.silence > PATIENCE {
                self.up = None;
            }
        } else if let Some(down) = &mut self.down {
            down.silence += 1;
            out.data = down.next(&mut self.queue);
            out.begins = out.data.is_some() && !std::mem::replace(&mut down.begun, true);
            if down.silence > PATIENCE {
                self.down = None;
            }
        }
        out
    }

    /// A control block from the phone.
    pub fn control(&mut self, block: &[u8]) {
        let mut bits = Bits(block, 8);
        match bits.take(6) {
            CONTROL_ACK if self.up.as_ref().is_some_and(|up| up.answer.is_some()) => self.up = None,
            DOWN_ACK => {
                let _transfer = bits.take(5);
                let everything = bits.take(1) == 1;
                let Some(down) = &mut self.down else { return };
                (down.answer, down.silence) = (None, 0);
                if everything && down.complete {
                    self.down = None;
                } else {
                    down.confirmed(bits.take(7), |i| bits.0.get((bits.1 + i) / 8).is_some_and(|b| b >> (7 - (bits.1 + i) % 8) & 1 == 1));
                }
            }
            _ => {}
        }
    }

    /// A data block from the phone; the frames complete with it.
    pub fn data(&mut self, block: &[u8]) -> Vec<Vec<u8>> {
        let (Some(up), &[head, about, number, ref rest @ ..]) = (&mut self.up, block) else { return Vec::new() };
        up.silence = 0;
        let Some(number) = whole(up.next, (number >> 1).into()) else { return Vec::new() };
        up.since += 1;
        if number < up.next || number >= up.next + WINDOW || head & 0xc0 != 0 {
            return Vec::new();
        }
        if head >> 2 & 0x0f == 0 {
            up.last = Some(number);
        }
        // Lengths, the phone's name and a word on the service wanted come before the data.
        let lengths = if block[2] & 1 == 1 { 0 } else { rest.iter().position(|b| b & 1 == 1).map_or(rest.len(), |n| n + 1) };
        let mut data = lengths;
        if about & 1 == 1 {
            if let Some(name) = rest.get(data..data + 4) {
                self.name = Some(u32::from_be_bytes(name.try_into().unwrap()));
            }
            data += 4;
        }
        if about & 0x40 != 0 {
            data += 1;
        }
        let kept = [&[lengths as u8], &rest[..lengths], rest.get(data..).unwrap_or_default()].concat();
        up.early.insert(number, kept);
        let mut frames = Vec::new();
        while let Some(block) = up.early.remove(&up.next) {
            up.next += 1;
            up.join(&block, &mut frames);
        }
        frames
    }
}

impl Up {
    fn join(&mut self, block: &[u8], frames: &mut Vec<Vec<u8>>) {
        let (lengths, mut data) = block[1..].split_at(block[0].into());
        for l in lengths {
            let (length, more) = ((l >> 2) as usize, l & 2 != 0);
            if length == 0 {
                break;
            }
            let (end, rest) = data.split_at(length.min(data.len()));
            self.frame.extend(end);
            frames.push(std::mem::take(&mut self.frame));
            data = if more { rest } else { &[] };
        }
        self.frame.extend(data);
        if self.last.is_some_and(|last| self.next > last) && !self.frame.is_empty() {
            frames.push(std::mem::take(&mut self.frame));
        }
    }

    /// Tell the phone what arrived.
    fn confirm(&mut self, name: Option<u32>) -> Block {
        let done = self.last.is_some_and(|last| self.next > last);
        (self.since, self.silence) = (0, if done { self.silence } else { 0 });
        // With everything there, the phone shall answer.
        let mut fields = vec![(1, 2), (0, 2), (done as u32, 1), (7, 3), (UP_ACK, 6), (0, 2), (0, 2), (0, 5)];
        // Least protection from now on; then what arrived, up to the first that did not.
        let after = self.early.last_key_value().map_or(self.next, |(last, _)| last + 1);
        fields.extend([(0, 1), (3, 2), (done as u32, 1), (after % NUMBERS, 7)]);
        fields.extend((1..=WINDOW).rev().map(|i| {
            let there = after.checked_sub(i).is_some_and(|n| n < self.next || self.early.contains_key(&n));
            (there as u32, 1)
        }));
        fields.extend(name.map_or(vec![(0, 1)], |name| vec![(1, 1), (name, 32)]));
        fields.extend([(0, 1); 4]);
        put(&fields, 23).try_into().unwrap()
    }
}

impl Down {
    /// Cut the next block from what waits.
    fn cut(&mut self, queue: &mut VecDeque<Vec<u8>>) -> Vec<u8> {
        let (mut lengths, mut data): (Vec<u8>, Vec<u8>) = Default::default();
        let mut room = ROOM;
        while room > 0 {
            if self.frame.is_empty() {
                self.frame = queue.pop_front().unwrap_or_default();
            }
            let left = self.frame.len();
            if left > room || left == room && queue.is_empty() {
                data.extend(self.frame.drain(..room));
                break;
            }
            if left == room {
                // The end fits only without a length, which has to be there as more follows.
                lengths.push(1);
                data.extend(self.frame.drain(..room - 1));
                break;
            }
            data.append(&mut self.frame);
            room -= left + 1;
            let more = room > 0 && !queue.is_empty();
            lengths.push((left as u8) << 2 | (more as u8) << 1 | 1);
            if !more {
                break;
            }
        }
        // Only the last length says that no other follows.
        let count = lengths.len();
        lengths.iter_mut().take(count.saturating_sub(1)).for_each(|l| *l &= !1);
        self.complete = self.frame.is_empty() && queue.is_empty();
        let number = ((self.first + self.sent.len() as u32) % NUMBERS) as u8;
        let mut block = vec![7, self.complete as u8, number << 1 | lengths.is_empty() as u8];
        block.extend(lengths);
        block.extend(data);
        block.resize(HEAD + ROOM, 0x2b);
        block
    }

    /// The next block to send, if there is one.
    fn next(&mut self, queue: &mut VecDeque<Vec<u8>>) -> Option<Vec<u8>> {
        self.answer = self.answer.and_then(|n| n.checked_sub(1));
        let again = self.sent.iter().position(|s| s.again);
        let at = again.or_else(|| {
            let room = !self.complete && self.sent.len() < WINDOW as usize;
            // Frames may have come while the window was open.
            (room && !(self.frame.is_empty() && queue.is_empty())).then(|| {
                let bytes = self.cut(queue);
                self.sent.push_back(Sent { bytes, ..Default::default() });
                self.sent.len() - 1
            })
        });
        // With nothing else to do, repeat the oldest, to be told what arrived.
        let at = at.or_else(|| if self.answer.is_none() { self.sent.iter().position(|s| !s.arrived) } else { None })?;
        self.sent[at].again = false;
        self.since += 1;
        let last = !self.sent.iter().any(|s| s.again) && (self.complete || self.sent.len() == WINDOW as usize);
        let mut block = self.sent[at].bytes.clone();
        if self.answer.is_none() && (last || self.since >= CONFIRM) {
            block[0] |= 0x08;
            (self.answer, self.since) = (Some(ANSWER), 0);
        }
        Some(block)
    }

    /// The phone has the blocks before this one for which `there` holds, the furthest back first.
    fn confirmed(&mut self, before: u32, there: impl Fn(usize) -> bool) {
        let ahead = before.wrapping_sub(self.first) % NUMBERS;
        if ahead > WINDOW {
            return;
        }
        let before = self.first + ahead;
        for i in 1..=WINDOW {
            let Some(at) = (before.wrapping_sub(i)).checked_sub(self.first).filter(|_| before >= i) else { continue };
            if let Some(sent) = self.sent.get_mut(at as usize) {
                sent.arrived |= there((WINDOW - i) as usize);
                sent.again = !sent.arrived;
            }
        }
        while self.sent.front().is_some_and(|s| s.arrived) {
            self.sent.pop_front();
            self.first += 1;
        }
    }
}

/// The phone's side, for tests: one that loses some blocks.
#[cfg(test)]
pub mod phone {
    use super::*;

    #[derive(Default)]
    pub struct Far {
        pub got: Vec<Vec<u8>>,
        up: Up,
        /// Blocks to send, without their number, and which of them the network has.
        out: Vec<(Vec<u8>, bool)>,
        at: usize,
        /// Loses one of so many blocks, both ways, as if by chance.
        loses: usize,
        count: usize,
    }

    impl Far {
        pub fn losing(loses: usize) -> Far {
            Far { loses, ..Default::default() }
        }

        fn lost(&mut self) -> bool {
            self.count = self.count.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
            self.loses > 0 && (self.count >> 16) % self.loses == 0
        }

        /// Have these frames sent once there is a grant. Uses the network's own way to cut them.
        pub fn send(&mut self, name: u32, frames: &[Vec<u8>]) {
            let (mut queue, mut down): (VecDeque<_>, Down) = (frames.to_vec().into(), Down::default());
            let mut blocks = Vec::new();
            while !down.complete {
                let mut b = down.cut(&mut queue);
                // Ours do not carry the phone's name; put it in all of them.
                let lengths = if b[2] & 1 == 1 { 0 } else { b[3..].iter().position(|b| b & 1 == 1).unwrap() + 1 };
                b.splice(HEAD + lengths..HEAD + lengths, name.to_be_bytes());
                b[1] = 1;
                blocks.push((b, false));
                down.sent.push_back(Sent::default());
                down.first = 0;
            }
            let count = blocks.len();
            for (i, (b, _)) in blocks.iter_mut().enumerate() {
                b[0] = ((count - 1 - i).min(15) as u8) << 2;
            }
            (self.out, self.at) = (blocks, 0);
        }

        /// Take part in a block period; frames the network got.
        pub fn period(&mut self, net: &mut Blocks) -> Vec<Vec<u8>> {
            let p = net.period();
            if p.begins {
                self.up = Up::default();
            }
            if let Some(data) = p.data.filter(|_| !self.lost()) {
                let number = whole(self.up.next, (data[2] >> 1).into()).unwrap();
                if data[1] & 1 == 1 {
                    self.up.last = Some(number);
                }
                if number >= self.up.next {
                    let lengths = if data[2] & 1 == 1 { 0 } else { data[3..].iter().position(|b| b & 1 == 1).unwrap() + 1 };
                    self.up.early.insert(number, [&[lengths as u8], &data[3..]].concat());
                }
                while let Some(b) = self.up.early.remove(&self.up.next) {
                    self.up.next += 1;
                    self.up.join(&b, &mut self.got);
                }
                if data[0] & 8 != 0 && !self.lost() {
                    let done = self.up.last.is_some_and(|l| self.up.next > l);
                    let sample = self.up.confirm(None);
                    let mut bits = Bits(&sample, 27);
                    let mut fields = vec![(1, 2), (0, 6), (DOWN_ACK, 6), (0, 5), (done as u32, 1), (bits.take(7), 7)];
                    (0..64).for_each(|_| fields.push((bits.take(1), 1)));
                    net.control(&put(&fields, 23));
                }
            }
            if let Some(c) = p.control.filter(|_| !self.lost()) {
                let mut bits = Bits(&c, 26);
                let (done, before) = (bits.take(1) == 1, bits.take(7));
                let before = (0..).map(|round| before as usize + round * 128).find(|b| b + 64 > self.out.iter().position(|o| !o.1).unwrap_or(0)).unwrap();
                for i in (1..=64).rev() {
                    let there = bits.take(1) == 1;
                    if let Some(o) = before.checked_sub(i).and_then(|i| self.out.get_mut(i)) {
                        o.1 |= there;
                    }
                }
                if done && !self.lost() {
                    net.control(&put(&[(1, 2), (0, 6), (CONTROL_ACK, 6)], 23));
                }
            }
            if p.wanted {
                let first = self.out.iter().position(|o| !o.1).unwrap_or(0);
                // New ones in the window first, then what is missing.
                let end = self.out.len().min(first + 64);
                self.at = (self.at..end).chain(first..end).find(|i| !self.out[*i].1).unwrap_or(first);
                if let Some((b, _)) = self.out.get(self.at).cloned() {
                    let mut b = b;
                    b[2] = b[2] & 1 | (self.at as u8 & 127) << 1;
                    self.at += 1;
                    if !self.lost() {
                        return net.data(&b);
                    }
                }
            }
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::phone::Far;
    use super::*;

    fn frames(sizes: &[usize]) -> Vec<Vec<u8>> {
        sizes.iter().enumerate().map(|(i, n)| (0..*n).map(|b| (b * 7 + i) as u8).collect()).collect()
    }

    /// Sizes around those of blocks, one or several to a frame, and more than the numbers go round.
    const SIZES: [&[usize]; 9] = [&[1], &[49], &[50], &[51], &[50, 50, 3], &[49, 1, 48, 1, 1, 49], &[100, 99, 98], &[500; 30], &[7; 100]];

    #[test]
    fn frames_reach_the_phone() {
        for loses in [0, 7, 5, 3] {
            for sizes in SIZES {
                let (mut net, mut far) = (Blocks { name: Some(5), ..Default::default() }, Far::losing(loses));
                let frames = frames(sizes);
                frames.iter().for_each(|f| net.send(f.clone()));
                assert_eq!(net.waiting(), Some(5));
                net.tuned(true);
                let mut periods = 0;
                while net.down.is_some() && periods < 3000 {
                    far.period(&mut net);
                    periods += 1;
                }
                assert!(far.got == frames, "{sizes:?} with one block of {loses} lost");
                net.tuned(false);
                assert_eq!(net.waiting(), None);
                if loses == 0 {
                    let blocks = sizes.iter().sum::<usize>() / 40 + 12;
                    assert!(periods <= blocks, "{periods} for {sizes:?}");
                }
            }
        }
    }

    #[test]
    fn frames_come_from_the_phone() {
        for loses in [0, 7, 5, 3] {
            for sizes in SIZES {
                let (mut net, mut far) = (Blocks::default(), Far::losing(loses));
                let frames = frames(sizes);
                far.send(0xc012_3456, &frames);
                net.grant();
                net.tuned(true);
                let (mut got, mut periods) = (Vec::new(), 0);
                while net.up.is_some() && periods < 3000 {
                    got.extend(far.period(&mut net));
                    periods += 1;
                }
                assert!(got == frames, "{sizes:?} with one block of {loses} lost: {} of {}", got.len(), frames.len());
                assert_eq!(net.name, Some(0xc012_3456));
            }
        }
    }

    #[test]
    fn a_phone_that_goes_silent_is_given_up() {
        let mut net = Blocks { name: Some(1), ..Default::default() };
        net.send(vec![1; 200]);
        net.tuned(true);
        (0..=PATIENCE).for_each(|_| drop(net.period()));
        assert!(net.down.is_none());
        assert_eq!(net.period(), Period::default());
        net.tuned(false);
        net.grant();
        net.tuned(true);
        assert!(net.period().wanted);
        (0..=PATIENCE).for_each(|_| drop(net.period()));
        assert_eq!(net.period(), Period::default());
    }

    #[test]
    fn broken_blocks_are_harmless() {
        for fill in [0, 1, 0x55, 0xaa, 0xff] {
            for length in 0..60 {
                for down in [false, true] {
                    let mut net = Blocks { name: Some(1), ..Default::default() };
                    net.send(vec![1; 200]);
                    if !down {
                        net.grant();
                    }
                    net.tuned(true);
                    net.period();
                    net.data(&vec![fill; length]);
                    net.control(&vec![fill; length]);
                    for kind in [CONTROL_ACK, DOWN_ACK] {
                        let mut block = vec![fill; length.max(2)];
                        block[1] = (kind as u8) << 2 | fill & 3;
                        net.control(&block);
                    }
                    net.period();
                }
            }
        }
    }
}

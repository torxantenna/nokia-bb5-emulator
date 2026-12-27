//! A network that is not ours, in place of `Gsm`: blocks come and go in packets, with the numbers of
//! their frames, and the network's clock is the one that counts. Several phones may share its cell.
//! There are no sockets here; `osmocom` has those.

use super::{cell, Block, Way};
use std::collections::VecDeque;

/// Part of a channel that a block is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Broadcast,
    Common,
    /// A phone's request for a channel: a single byte.
    Request,
    Small,
    SmallSlow,
    Speech,
    SpeechSlow,
}

/// A block on its way, in either direction.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Packet {
    /// The first of its frames. From the network, counted up to `cell::FRAMES`.
    pub frame: u64,
    /// The cell's channel, the timeslot in it, and the part of that for one phone.
    pub channel: u16,
    pub slot: u8,
    pub sub: u8,
    pub part: Part,
    pub data: Vec<u8>,
}

/// Messages that give a phone a channel (GSM 04.08, 9.1.18 and 9.1.2).
const GRANT: u8 = 0x3f;
const MOVE: u8 = 0x2e;
/// A jump of the clock by more frames is another network, or the same after a restart.
const JUMP: u64 = 1000;
/// A phone this far behind (four seconds) has lost the cell; its answers would come too late.
const LATE: u64 = 870;
/// A phone listens this far behind the clock, so that blocks are there in time.
const BEHIND: u64 = 4;

/// The network's clock goes on for so long without a word from it. A cell with nothing to say is quiet for 37
/// frames in each round.
const QUIET: u64 = 60;

/// Blocks kept for a phone that does not take them: more than come in the time that makes it late.
const ENOUGH: usize = 1000;

/// The network as heard by one phone.
#[derive(Default)]
pub struct Outside {
    /// The newest frame heard of, counted on beyond `cell::FRAMES`, and never small.
    newest: Option<u64>,
    /// Frames that have passed since then.
    since: u64,
    /// The phone goes by the network's clock.
    joined: bool,
    channel: u16,
    /// The phone's own channel: timeslot and part.
    small: (u8, u8),
    speech: u8,
    /// What the phone asked for a channel with, and in which frame; the last three times.
    asked: VecDeque<(u8, u64)>,
    down: VecDeque<Packet>,
    /// Waits for its frame, and the frame the phone is in.
    up: Vec<Packet>,
    at: u64,
    /// Log to standard error when the phone joins and leaves.
    pub verbose: bool,
}

impl Outside {
    pub fn new() -> Outside {
        Outside { channel: cell::CHANNEL, ..Default::default() }
    }

    /// There is a network.
    pub fn alive(&self) -> bool {
        self.newest.is_some()
    }

    /// The phone has found it.
    pub fn joined(&self) -> bool {
        self.joined
    }

    pub fn channel(&self) -> u16 {
        self.channel
    }

    /// The phone turns to this network's clock: the frame for it to be in now.
    pub fn join(&mut self) -> Option<u64> {
        self.down.clear();
        self.joined = self.alive();
        self.note("the phone follows the network");
        self.clock().map(|n| n - BEHIND)
    }

    /// The network's frame now.
    fn clock(&self) -> Option<u64> {
        self.newest.map(|n| n + self.since)
    }

    /// So many frames have passed since the last packet.
    pub fn passed(&mut self, frames: u64) {
        self.since = frames.min(QUIET);
    }

    /// The phone no longer follows.
    pub fn leave(&mut self) {
        if self.joined {
            self.note("the phone leaves the network");
        }
        self.joined = false;
        self.asked.clear();
        self.down.clear();
        self.up.clear();
    }

    /// For a phone that starts again.
    pub fn restarted(mut self) -> Outside {
        self.leave();
        self
    }

    fn note(&self, what: &str) {
        if self.verbose {
            eprintln!("  frame {}: {what}", self.newest.unwrap_or(0));
        }
    }

    /// Nothing is heard of the network any more.
    pub fn gone(&mut self) {
        self.note("the network is gone");
        self.leave();
        self.newest = None;
    }

    /// How many frames a phone in this one may go on.
    pub fn leash(&mut self, frame: u64) -> Option<u64> {
        self.at = frame;
        let newest = self.clock().filter(|_| self.joined)?;
        if newest > frame + LATE {
            self.note("the phone is too slow");
            self.leave();
            return None;
        }
        Some(newest.saturating_sub(frame))
    }

    /// A packet from the network.
    pub fn heard(&mut self, mut packet: Packet) {
        let frame = packet.frame % cell::FRAMES;
        let newest = match self.newest {
            Some(newest) => {
                // The nearest frame with that number.
                let ahead = (frame + cell::FRAMES - newest % cell::FRAMES) % cell::FRAMES;
                packet.frame = if ahead < cell::FRAMES / 2 { newest + ahead } else { newest + ahead - cell::FRAMES };
                if packet.frame.abs_diff(newest) > JUMP {
                    self.gone();
                }
                newest.max(packet.frame)
            }
            None => 0,
        };
        self.since = 0;
        if self.newest.is_none() {
            packet.frame = frame + cell::FRAMES;
            self.newest = Some(packet.frame);
        } else {
            self.newest = Some(newest);
        }
        if packet.part == Part::Broadcast {
            self.channel = packet.channel;
        }
        if self.joined && packet.channel == self.channel {
            self.down.push_back(packet);
            if self.down.len() > ENOUGH {
                self.down.pop_front();
            }
        }
    }

    /// The frame of the next block.
    pub fn next(&self) -> Option<u64> {
        self.down.front().map(|p| p.frame)
    }

    /// The next block, if it is one for a phone on a channel of its own, for speech or not, or on none.
    pub fn take(&mut self, own: Option<bool>) -> Option<(Part, u64, Block)> {
        let p = self.down.pop_front()?;
        let data: Block = p.data.try_into().ok()?;
        let ours = match p.part {
            Part::Broadcast | Part::Common => own.is_none(),
            Part::Small | Part::SmallSlow => own == Some(false) && (p.slot, p.sub) == self.small,
            Part::Speech | Part::SpeechSlow => own == Some(true) && p.slot == self.speech,
            Part::Request => false,
        };
        if !ours {
            return None;
        }
        match (p.part, &data) {
            (Part::Common, [_, cell::RADIO, GRANT, _, kind, _, _, asked, high, low, ..]) => {
                if self.asked.iter().any(|&(number, frame)| (number, cell::when(frame)) == (*asked, [*high, *low])) {
                    self.asked.clear();
                    self.given(*kind);
                }
            }
            (Part::Small | Part::Speech, [_, control, _, cell::RADIO, MOVE, kind, ..]) if control & 1 == 0 => self.given(*kind),
            _ => {}
        }
        Some((p.part, p.frame, data))
    }

    /// A channel of its own, as in a channel description (GSM 04.08, 10.5.2.5).
    fn given(&mut self, kind: u8) {
        let slot = kind & 7;
        match kind >> 3 {
            1 => self.speech = slot,
            four @ 4..=7 => self.small = (slot, four & 3),
            eight @ 8..=15 => self.small = (slot, eight & 7),
            _ => {}
        }
    }

    /// The phone asks for a channel in this frame.
    pub fn access(&mut self, number: u8, frame: u64) {
        self.asked.push_back((number, frame));
        if self.asked.len() > 3 {
            self.asked.pop_front();
        }
        self.send(frame, (0, 0), Part::Request, &[number]);
    }

    /// The phone has a channel, and drops requests whose turn has not come.
    pub fn enough(&mut self) {
        self.up.retain(|p| p.part != Part::Request || p.frame <= self.at);
    }

    /// The phone sends a block.
    pub fn up(&mut self, way: Way, speech: bool, block: &[u8], frame: u64) {
        let (place, part) = match (way, speech) {
            (Way::Slow, true) => ((self.speech, 0), Part::SpeechSlow),
            (Way::Slow, false) => (self.small, Part::SmallSlow),
            (Way::Small, _) => (self.small, Part::Small),
            (Way::Fast, _) => ((self.speech, 0), Part::Speech),
        };
        if block.len() == size_of::<Block>() {
            self.send(frame, place, part, block);
        }
    }

    fn send(&mut self, frame: u64, (slot, sub): (u8, u8), part: Part, data: &[u8]) {
        self.up.push(Packet { frame, channel: self.channel, slot, sub, part, data: data.to_vec() });
    }

    /// Take what the phone has sent up to the frame it is in.
    pub fn sent(&mut self) -> Vec<Packet> {
        let at = self.at;
        self.up.extract_if(.., |p| p.frame <= at).map(|p| Packet { frame: p.frame % cell::FRAMES, ..p }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(frame: u64, part: Part, slot: u8, sub: u8, start: &[u8]) -> Packet {
        Packet { frame, channel: 20, slot, sub, part, data: cell::filled(start).to_vec() }
    }

    fn joined(frame: u64) -> Outside {
        let mut o = Outside::new();
        o.heard(packet(frame, Part::Broadcast, 0, 0, &[]));
        o.join().unwrap();
        o
    }

    #[test]
    fn the_clock_goes_on_beyond_its_end() {
        let mut o = joined(cell::FRAMES - 3);
        let start = o.newest.unwrap();
        o.heard(packet(2, Part::Common, 0, 0, &[]));
        assert_eq!((o.newest, o.next()), (Some(start + 5), Some(start + 5)));
        // One that comes late changes nothing.
        o.heard(packet(cell::FRAMES - 1, Part::Common, 0, 0, &[]));
        assert_eq!((o.newest, o.joined()), (Some(start + 5), true));
        assert_eq!(o.leash(start), Some(5));
        // It goes on while the network is quiet, but not for ever.
        o.passed(37);
        assert_eq!(o.leash(start), Some(42));
        o.passed(5000);
        assert_eq!(o.leash(start), Some(5 + QUIET));
        o.heard(packet(6, Part::Common, 0, 0, &[]));
        assert_eq!((o.leash(start), o.leash(start + 20)), (Some(9), Some(0)));
        // Another clock.
        o.heard(packet(500_000, Part::Common, 0, 0, &[]));
        assert!(!o.joined() && o.alive() && o.next().is_none());
    }

    #[test]
    fn a_slow_phone_loses_the_cell() {
        let mut o = joined(1000);
        let start = o.newest.unwrap();
        o.heard(packet(1000 + LATE, Part::Common, 0, 0, &[]));
        assert_eq!(o.leash(start), Some(LATE));
        assert_eq!(o.leash(start - 1), None);
        assert!(!o.joined() && o.alive());
        o.gone();
        assert!(!o.alive() && o.join().is_none());
    }

    #[test]
    fn only_its_own_channel() {
        let mut o = joined(1000);
        let at = cell::FRAMES + 1010;
        o.access(0x17, at);
        o.leash(at - 1);
        assert!(o.sent().is_empty(), "too early");
        o.leash(at);
        assert_eq!(o.sent()[0].data, [0x17]);
        let grant = |number, frame, kind| {
            let [high, low] = cell::when(frame);
            packet(1001, Part::Common, 0, 0, &[0x2d, 6, 0x3f, 0, kind, 0x20, 20, number, high, low, 0, 0])
        };
        // One for another phone, one from another time, ours, and one for a phone that asked likewise later.
        for (p, small) in [(grant(0x18, at, 0x28), (0, 0)), (grant(0x17, at + 1, 0x28), (0, 0)), (grant(0x17, at, 0x39), (1, 3)), (grant(0x17, at, 0x20), (1, 3))] {
            o.heard(p);
            assert!(o.take(None).is_some());
            assert_eq!(o.small, small);
        }
        for (slot, sub, ours) in [(1, 3, true), (1, 2, false), (0, 3, false)] {
            o.heard(packet(1002, Part::Small, slot, sub, &[3, 3, 1]));
            assert_eq!(o.take(Some(false)).is_some(), ours);
        }
        // Move to timeslot 5.
        o.heard(packet(1003, Part::Small, 1, 3, &[3, 0, 0x2d, 6, 0x2e, 0x0d, 0x20, 20]));
        assert!(o.take(Some(false)).is_some());
        o.up(Way::Fast, true, &[0; 23], 7);
        o.up(Way::Slow, true, &[0; 23], 7);
        o.up(Way::Slow, false, &[0; 23], 7);
        assert_eq!(o.sent().iter().map(|p| (p.slot, p.sub, p.part)).collect::<Vec<_>>(), [(5, 0, Part::Speech), (5, 0, Part::SpeechSlow), (1, 3, Part::SmallSlow)]);
    }

    #[test]
    fn broken_packets_are_harmless() {
        let mut o = joined(1000);
        for part in [Part::Broadcast, Part::Common, Part::Request, Part::Small, Part::SmallSlow, Part::Speech, Part::SpeechSlow] {
            for length in 0..40 {
                for own in [None, Some(false), Some(true)] {
                    o.heard(Packet { frame: u64::MAX, channel: 20, slot: 255, sub: 255, part, data: vec![0xff; length] });
                    o.join();
                    o.heard(Packet { frame: u64::MAX, channel: 20, slot: 255, sub: 255, part, data: vec![0xff; length] });
                    o.take(own);
                    o.up(Way::Small, false, &vec![0; length], u64::MAX);
                }
            }
        }
    }
}

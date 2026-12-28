//! Stand-in for the DSP's work on GSM: it finds the cell, keeps the time of its frames, and passes blocks
//! between the phone's own software and a network, ours in `gsm` or one from outside. There is no radio, and no speech.
//! See `docs/radio-study.md` for the messages.

use super::{CPU_HZ, DEVICE, MCU, MEDIUM};
use crate::gsm::outside::{Outside, Part};
use crate::gsm::{cell, Block, Gsm, Way};
use crate::state::{numbered, state};

/// Phonet resources of the two radios, and the object that listens to the first. That of the second
/// differs between versions of the firmware.
pub const GSM: u8 = 0xf0;
/// Data blocks of packet data, and the object that takes them.
pub const PACKETS: u8 = 0xfd;
const PACKETS_OBJECT: u8 = 0x25;
pub const WIDEBAND: u8 = 0xed;
const GSM_OBJECT: u8 = 0x03;

/// From the phone: which channel to listen to and send on, a request for a channel, measure the cell,
/// a block, only keep the time, stop that, look at what is on the air (again), find one of these cells.
const TUNE: u8 = 0x02;
const ACCESS: u8 = 0x0c;
const MEASURE: u8 = 0x0f;
const UP: u8 = 0x1b;
const KEEP_TIME: u8 = 0x28;
const KEPT_TIME: u8 = 0x29;
const LOOK: u8 = 0x55;
const LOOK_AGAIN: u8 = 0x57;
const FIND: u8 = 0x56;
const FIND_AGAIN: u8 = 0x58;
/// To the phone: a block, how well the cell is heard, the request was sent, a block can be sent, a cell
/// was found, tuned, not found, what is on the air, the cell is lost, and answers to the two about time.
const DOWN: u8 = 0x80;
const LEVEL: u8 = 0x83;
const ASKED: u8 = 0x84;
const READY: u8 = 0x86;
const FOUND: u8 = 0x88;
const TUNED: u8 = 0x89;
const NOT_FOUND: u8 = 0x8a;
const SEEN: u8 = 0x8b;
const LOST: u8 = 0x8c;
const TIME_KEPT: u8 = 0x91;
const TIME_LEFT: u8 = 0x92;
/// The same for 3G: look for cells, switch off for good or in favour of GSM; and there are none, off, off.
const WIDE_LOOK: u8 = 0x5b;
const WIDE_OFF: u8 = 0x1f;
const FOR_GSM: u8 = 4;
const WIDE_NOTHING: u8 = 0x71;
const WIDE_IS_OFF: u8 = 0x97;
const GSM_INSTEAD: u8 = 0xed;

/// Kinds of channel, as the phone and we name them in `TUNE`, `UP`, `READY` and `DOWN`.
const BEACON: u8 = 0x40;
const BROADCAST: u8 = 0x50;
const COMMON: u8 = 0x60;
const SLOW: u8 = 0x70;
const SMALL: u8 = 0x80;
const FAST: u8 = 0xb0;
const SPEECH: u8 = 0xc1;
const PACKET: u8 = 0x91;

/// About packets, from the phone: a data block. To the phone: one arrived, one is wanted, a transfer begins.
const DATA_UP: u8 = 0x01;
const DATA_DOWN: u8 = 0x80;
const DATA_WANTED: u8 = 0x81;
const DATA_BEGINS: u8 = 0x82;
/// How well data is protected: from the best (23 bytes in a block) to the least (53).
const PROTECTION: [(u8, usize); 4] = [(0x91, 23), (0x92, 33), (0x93, 39), (0x94, 53)];

/// Where a block says that it could not be read.
const UNREADABLE: usize = 12;

/// Bands of 900 MHz (channels from 1), and of 1800 and 850 MHz (from 128).
const LOW_BAND: u8 = 0x03;
/// Channels in an answer about the air, and what an empty one sounds like, in dBm.
const LOOKED_AT: usize = 40;
const NOISE: i8 = -110;
/// How long the DSP looks around.
const LOOKING: u64 = CPU_HZ / 5;
/// 26 frames take 120 ms. A round has 51 frames.
const FRAMES: u64 = 26;
const FRAMES_TAKE: u64 = CPU_HZ / 25 * 3;
const ROUND: u64 = 51;
/// Longer than any wait between two requests for a channel.
const LONGEST: u64 = 1000;
/// The level is told once in so many frames, in this one.
const LEVEL_EVERY: u64 = 104;
const LEVEL_AT: u64 = 7;

numbered!(
    /// What the phone listens to.
    Tuned { Nothing, Cell, Small, Speech, Packets }
);

#[derive(Default)]
pub struct Radio {
    tuned: Tuned,
    /// The next frame whose end matters.
    next: u64,
    measuring: bool,
    /// How far the frames of a network from outside are ahead of our own count; 0 for our network.
    ahead: u64,
}
state!(Radio { tuned, next, measuring, ahead });

/// The network at the other end.
pub enum Air<'a> {
    Own(&'a mut Gsm),
    Outside(&'a mut Outside),
}

impl Air<'_> {
    fn channel(&self) -> u16 {
        match self {
            Air::Own(_) => cell::CHANNEL,
            Air::Outside(o) => o.channel(),
        }
    }

    /// There is a network, whether the phone knows it or not.
    fn there(&self) -> bool {
        match self {
            Air::Own(_) => true,
            Air::Outside(o) => o.alive(),
        }
    }

    fn lost(&mut self) {
        match self {
            Air::Own(gsm) => gsm.lost(),
            Air::Outside(o) => o.leave(),
        }
    }
}

type Messages = Vec<(u64, Vec<u8>)>;

/// The frame going on, and when one ends.
fn frame(now: u64) -> u64 {
    now * FRAMES / FRAMES_TAKE
}

fn end(frame: u64) -> u64 {
    ((frame + 1) * FRAMES_TAKE).div_ceil(FRAMES)
}

fn frame_bytes(frame: u64) -> [u8; 3] {
    let [_, a, b, c] = ((frame % cell::FRAMES) as u32).to_be_bytes();
    [a, b, c]
}

fn message(id: u8, contents: &[u8]) -> Vec<u8> {
    let [high, low] = (4 + contents.len() as u16).to_be_bytes();
    [&[MEDIUM, MCU, DEVICE, GSM, high, low, GSM_OBJECT, 0, 0, id][..], contents].concat()
}

fn wide_message(object: u8, contents: &[u8]) -> Vec<u8> {
    let [high, low] = (3 + contents.len() as u16).to_be_bytes();
    [&[MEDIUM, MCU, DEVICE, WIDEBAND, high, low, object, 0, 0][..], contents].concat()
}

fn packet_message(id: u8, contents: &[u8]) -> Vec<u8> {
    let [high, low] = (4 + contents.len() as u16).to_be_bytes();
    [&[MEDIUM, MCU, DEVICE, PACKETS, high, low, PACKETS_OBJECT, 0, 0, id][..], contents].concat()
}

/// A block whose first frame was this one.
fn block(channel: u16, kind: u8, first: u64, data: &[u8]) -> Vec<u8> {
    let ([a, b, c], [high, low]) = (frame_bytes(first), channel.to_be_bytes());
    message(DOWN, &[&[kind, cell::COLOUR, 0, a, b, c, high, low, 0, 0], data].concat())
}

impl Radio {
    /// The network's frame going on, and when one of its frames ends.
    fn frame_at(&self, now: u64) -> u64 {
        frame(now).wrapping_add(self.ahead)
    }

    fn end(&self, frame: u64) -> u64 {
        end(frame.wrapping_sub(self.ahead).min(u64::MAX >> 32))
    }

    pub fn speaking(&self) -> bool {
        self.tuned == Tuned::Speech
    }

    /// The frame at whose end a block from outside is complete, if that is before the next that matters.
    fn arrives(&self, air: &Air) -> Option<u64> {
        let Air::Outside(o) = air else { return None };
        o.next().map(|first| first + 3).filter(|last| *last <= self.next)
    }

    /// When the next frame that matters ends.
    pub fn due(&self, air: &Air) -> Option<u64> {
        (self.tuned != Tuned::Nothing).then(|| self.end(self.arrives(air).unwrap_or(self.next)))
    }

    /// The phone listens to the network that there is, not to one from before it was saved.
    fn knows(&self, air: &Air) -> bool {
        match air {
            Air::Own(_) => self.ahead == 0,
            Air::Outside(o) => o.joined(),
        }
    }

    /// How long the phone may run until it is as far as the network, if it follows one.
    pub fn leash(&self, outside: &mut Outside, now: u64) -> Option<u64> {
        let at = self.frame_at(now);
        outside.leash(at).map(|frames| if frames == 0 { 0 } else { self.end(at + frames - 1).saturating_sub(now) })
    }

    /// What happens on the phone's channel up to now. `level` is that of the cell in dBm, if there is one.
    pub fn step(&mut self, air: &mut Air, level: Option<i8>, now: u64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while self.due(air).is_some_and(|due| due <= now) {
            let arrived = self.arrives(air).is_some();
            match level.filter(|_| self.knows(air)) {
                Some(_) if arrived => {
                    self.pass_on(air, &mut out);
                    continue;
                }
                Some(level) => self.frame(air, level, now, &mut out),
                None if self.tuned == Tuned::Cell => {
                    air.lost();
                    *self = Radio::default();
                    out.push(message(LOST, &[0; 4]));
                    break;
                }
                // On a channel of its own, the phone counts unreadable blocks.
                None => {
                    air.lost();
                    self.silence(air.channel(), &mut out);
                }
            }
            self.next = (self.next + 1..).find(|f| self.matters(*f)).unwrap();
        }
        out
    }

    /// Whether something happens at the end of this frame. Blocks take four frames, and are named after
    /// the first.
    fn matters(&self, frame: u64) -> bool {
        self.measuring && frame % LEVEL_EVERY == LEVEL_AT
            || match self.tuned {
                Tuned::Nothing => false,
                Tuned::Cell => matches!(frame % ROUND, 5 | 15 | 19),
                Tuned::Small => matches!(frame % ROUND, 0 | 25 | 36 | 45),
                // Twice in 26 frames is often enough; a real channel has room for six blocks.
                Tuned::Speech => matches!(frame % FRAMES, 5 | 12 | 18 | 25),
                // Three times four frames, and one for other things.
                Tuned::Packets => matches!(frame % FRAMES % 13, 3 | 7 | 11),
            }
    }

    /// Give the phone a block from outside, if it is for it.
    fn pass_on(&self, air: &mut Air, out: &mut Vec<Vec<u8>>) {
        let Air::Outside(o) = air else { return };
        let own = match self.tuned {
            Tuned::Small => Some(false),
            Tuned::Speech => Some(true),
            _ => None,
        };
        if let Some((part, first, data)) = o.take(own) {
            let kind = match part {
                Part::Broadcast => BROADCAST,
                Part::Common | Part::Request => COMMON,
                Part::Small => SMALL,
                Part::Speech => FAST,
                Part::SmallSlow | Part::SpeechSlow => SLOW,
            };
            out.push(block(o.channel(), kind, first, &data));
        }
    }

    fn frame(&mut self, air: &mut Air, level: i8, now: u64, out: &mut Vec<Vec<u8>>) {
        let (at, first) = (self.next, self.next.saturating_sub(3));
        if self.measuring && at % LEVEL_EVERY == LEVEL_AT {
            out.push(message(LEVEL, &[0, 0, level as u8, level as u8, 0, 0, 0, 0, 0, 0]));
        }
        let ready = |kind| message(READY, &[kind, 0]);
        let round = at / ROUND;
        // When the phone can send.
        match (self.tuned, at % ROUND, at % FRAMES) {
            (Tuned::Small, 36, _) => out.push(ready(SMALL)),
            (Tuned::Small, 0, _) if round % 2 == 0 => out.push(ready(SLOW)),
            (Tuned::Speech, _, 12) => out.push(ready(FAST)),
            (Tuned::Speech, _, 25) if at / FRAMES % 4 == 3 => out.push(ready(SLOW)),
            _ => {}
        }
        // What our network sends.
        let Air::Own(gsm) = air else { return };
        if self.tuned == Tuned::Packets && matches!(at % FRAMES % 13, 3 | 7 | 11) {
            return packets(gsm, first, now, out);
        }
        let mut pass = |kind, data: Option<Block>| out.extend(data.map(|d| block(cell::CHANNEL, kind, first, &d)));
        match (self.tuned, at % ROUND, at % FRAMES) {
            (Tuned::Cell, 5, _) => pass(BROADCAST, Some(cell::broadcast(round))),
            (Tuned::Cell, 15 | 19, _) => pass(COMMON, Some(gsm.common(first, now))),
            (Tuned::Small, 25, _) => pass(SMALL, gsm.down(Way::Small, now)),
            (Tuned::Small, 45, _) if round % 2 == 0 => pass(SLOW, gsm.down(Way::Slow, now)),
            (Tuned::Speech, _, 5 | 18) => pass(FAST, gsm.down(Way::Fast, now)),
            (Tuned::Speech, _, 25) if at / FRAMES % 4 == 1 => pass(SLOW, gsm.down(Way::Slow, now)),
            _ => {}
        }
    }

    /// What a phone on a channel of its own gets without a network.
    fn silence(&self, channel: u16, out: &mut Vec<Vec<u8>>) {
        let (at, first) = (self.next, self.next.saturating_sub(3));
        if self.measuring && at % LEVEL_EVERY == LEVEL_AT {
            out.push(message(LEVEL, &[0, 0, NOISE as u8, NOISE as u8, 0, 0, 0, 0, 0, 0]));
        }
        let slow = match self.tuned {
            Tuned::Speech => at % (4 * FRAMES) == 2 * FRAMES - 1,
            _ => at % (2 * ROUND) == 45,
        };
        if slow {
            let mut block = block(channel, SLOW, first, &[0; 23]);
            block[UNREADABLE] = 1;
            out.push(block);
        }
    }

    /// A message from the phone, and the answers with the time each comes.
    pub fn receive(&mut self, m: &[u8], air: &mut Air, level: Option<i8>, now: u64) -> Messages {
        let (Some(&resource), Some(&id)) = (m.get(3), m.get(9)) else { return Vec::new() };
        let contents = &m[10..];
        let b = |i: usize| contents.get(i).copied().unwrap_or(0);
        if resource == WIDEBAND {
            return match id {
                WIDE_LOOK => vec![(now + LOOKING, wide_message(m[7], &[WIDE_NOTHING, 0]))],
                WIDE_OFF => {
                    let done = if b(1) == FOR_GSM { GSM_INSTEAD } else { WIDE_IS_OFF };
                    vec![(now + CPU_HZ / 100, wide_message(m[7], &[done, 0, 0, 0, 0, 0, 0, 0]))]
                }
                _ => Vec::new(),
            };
        }
        if resource == PACKETS {
            if let (Air::Own(gsm), DATA_UP, Some(_)) = (air, id, level) {
                let length = PROTECTION.iter().find(|p| p.0 == b(1)).map_or(0, |p| p.1);
                gsm.packet_data(contents.get(2..2 + length).unwrap_or_default(), now);
            }
            return Vec::new();
        }
        // What is on the air, and what the phone hears of the network that it knows.
        let there = level.filter(|_| air.there());
        let level = level.filter(|_| self.knows(air));
        let at = self.frame_at(now);
        match id {
            LOOK | LOOK_AGAIN => vec![(now + LOOKING, message(SEEN, &seen(b(0), air.channel(), there)))],
            FIND | FIND_AGAIN => {
                let channels: Vec<u16> = contents.get(2..).unwrap_or_default().chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                if there.is_none() || !channels.contains(&air.channel()) {
                    return vec![(now + LOOKING, message(NOT_FOUND, &[0, 0, 0, 0, b(2), b(3), 0, 0]))];
                }
                if let (Air::Outside(o), Tuned::Nothing) = (&mut *air, self.tuned) {
                    self.ahead = o.join().unwrap_or(at).wrapping_sub(frame(now));
                }
                let at = self.frame_at(now);
                // A beacon to find the frequency by comes five times in a round, and what tells the
                // time in the frame after it.
                let first = (at + 4..).find(|f| f % ROUND < 50 && f % ROUND % 10 == 0).unwrap();
                let ([x, y, z], [high, low]) = (frame_bytes(first), air.channel().to_be_bytes());
                vec![
                    (self.end(first), message(FOUND, &[0, x, y, z, high, low, 0, 0])),
                    (self.end(first + 1), block(air.channel(), BEACON, first + 1, &cell::beacon(first + 1))),
                ]
            }
            TUNE => {
                let kinds = contents.get(6..10).unwrap_or_default();
                // A network with nothing smaller left gives a channel for speech for signalling alone.
                let tuned = if kinds.contains(&SPEECH) || kinds.contains(&FAST) {
                    Tuned::Speech
                } else if kinds.contains(&PACKET) {
                    Tuned::Packets
                } else if kinds.contains(&SMALL) {
                    Tuned::Small
                } else if kinds.iter().any(|k| *k != 0) {
                    Tuned::Cell
                } else {
                    Tuned::Nothing
                };
                if self.tuned != tuned {
                    self.tuned = tuned;
                    if let Air::Own(gsm) = &mut *air {
                        gsm.on_packets(tuned == Tuned::Packets, now);
                    }
                    self.next = at + 2;
                }
                self.measuring &= tuned != Tuned::Nothing;
                if let (Air::Outside(o), Tuned::Small | Tuned::Speech) = (air, tuned) {
                    o.enough();
                }
                vec![(self.end(at + 1), message(TUNED, &[b(12) >> 6 & 1, 0, 0, 0]))]
            }
            KEEP_TIME | KEPT_TIME => {
                if let Air::Outside(o) = air {
                    o.leave();
                }
                *self = Radio::default();
                vec![(now + CPU_HZ / 100, message(if id == KEEP_TIME { TIME_KEPT } else { TIME_LEFT }, &[0; 4]))]
            }
            MEASURE => {
                self.measuring = true;
                Vec::new()
            }
            ACCESS => {
                let sent = turn(at, contents);
                if level.is_some() {
                    match air {
                        Air::Own(gsm) => gsm.access(b(2), sent),
                        Air::Outside(o) => o.access(b(2), sent),
                    }
                }
                let [x, y, z] = frame_bytes(sent);
                vec![(self.end(sent), message(ASKED, &[b(2), x, y, z, 0, 0]))]
            }
            UP => {
                if let (Air::Own(gsm), PACKET, Some(_)) = (&mut *air, b(1), level) {
                    gsm.packet.control(contents.get(4..).unwrap_or_default());
                    return Vec::new();
                }
                let way = match b(1) {
                    SLOW => Way::Slow,
                    SMALL => Way::Small,
                    _ => Way::Fast,
                };
                if let Some(data) = contents.get(4..).filter(|_| level.is_some()) {
                    let data = &data[..data.len().min(23)];
                    match air {
                        Air::Own(gsm) => gsm.up(way, data, now),
                        Air::Outside(o) => o.up(way, self.tuned == Tuned::Speech, data, at),
                    }
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

/// What passes on the packet channel in these four frames. The slot is counted from the phone's own.
fn packets(gsm: &mut Gsm, first: u64, now: u64, out: &mut Vec<Vec<u8>>) {
    let ([a, b, c], period) = (frame_bytes(first), gsm.packets(now));
    if let Some(data) = period.control {
        let mut control = block(cell::CHANNEL, PACKET, first, &data);
        control[UNREADABLE] = 0;
        out.push(control);
    }
    if period.begins {
        out.push(packet_message(DATA_BEGINS, &[0, a, b, c, 0, 0]));
    }
    if let Some(data) = period.data {
        let protection = PROTECTION.iter().find(|p| p.1 == data.len()).unwrap().0;
        out.push(packet_message(DATA_DOWN, &[&[protection, 0, 0, a, b, c, 0, 0, 0, 0], &data[..]].concat()));
    }
    if period.wanted {
        out.push(packet_message(DATA_WANTED, &[1, a, b, c, 0, 0]));
    }
}

/// The frame for a request for a channel. After the first, the phone says from which frame on (the
/// lower half of its number) and how many turns to wait: it drew lots, so that phones do not disturb
/// each other again and again.
fn turn(at: u64, contents: &[u8]) -> u64 {
    let (from, turns) = match contents {
        [_, 1, _, turns, high, low, ..] => {
            let wait = u16::from_be_bytes([*high, *low]).wrapping_sub((at % cell::FRAMES) as u16) as u64;
            (at + if wait < LONGEST { wait } else { 0 }, *turns)
        }
        _ => (at, 0),
    };
    // Not every frame is for asking.
    let mut free = (from.max(at + 6)..).filter(|f| matches!(f % ROUND, 4 | 5 | 14..=36 | 45 | 46));
    free.nth(turns.into()).unwrap()
}

/// What is on the air in these bands, strongest first.
fn seen(bands: u8, channel: u16, level: Option<i8>) -> Vec<u8> {
    let low = bands & LOW_BAND != 0;
    let ours = level.filter(|_| low).map(|level| (channel, level));
    let others = (if low { 1 } else { 128 }..).filter(|c| *c != channel).map(|c| (c, NOISE));
    let list = ours.into_iter().chain(others).take(LOOKED_AT);
    [0, bands << 4].into_iter().chain(list.flat_map(|(channel, level)| [(channel >> 8) as u8, channel as u8, 0, level as u8])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gsm::outside::Packet;
    use crate::state::State;

    fn ask(radio: &mut Radio, gsm: &mut Gsm, level: Option<i8>, now: u64, id: u8, contents: &[u8]) -> Messages {
        radio.receive(&message(id, contents), &mut Air::Own(gsm), level, now)
    }

    fn tune(kinds: [u8; 4]) -> Vec<u8> {
        [&[4, 9, 1, 0, 0, 0][..], &kinds, &[0, 20, 0x40, 0]].concat()
    }

    #[test]
    fn a_cell_is_found_and_lost() {
        let (mut r, mut g, level) = (Radio::default(), Gsm::new("Emulator"), Some(-60));
        let seen = &ask(&mut r, &mut g, level, 0, LOOK, &[3, 5])[0].1;
        assert_eq!((seen.len(), &seen[9..20]), (172, &[SEEN, 0, 0x30, 0, 20, 0, -60i8 as u8, 0, 1, 0, NOISE as u8][..]));
        assert_eq!(ask(&mut r, &mut g, level, 0, LOOK, &[12, 6])[0].1[13], 128);
        let found = ask(&mut r, &mut g, level, 0, FIND, &[3, 5, 0, 20, 0xff, 0xff]);
        assert_eq!((found.len(), found[0].1[9], found[1].1[10]), (2, FOUND, BEACON));
        assert_eq!(ask(&mut r, &mut g, None, 0, FIND, &[3, 5, 0, 20])[0].1[9], NOT_FOUND);
        assert_eq!(ask(&mut r, &mut g, level, 0, FIND, &[3, 5, 0, 21])[0].1[9], NOT_FOUND);

        assert_eq!(r.due(&Air::Own(&mut g)), None);
        assert_eq!(ask(&mut r, &mut g, level, 0, TUNE, &tune([BROADCAST, BROADCAST, 0, 0]))[0].1[10], 1);
        ask(&mut r, &mut g, level, 0, MEASURE, &[]);
        let mut kinds = [0; 3];
        while let Some(due) = r.due(&Air::Own(&mut g)).filter(|due| *due < 10 * CPU_HZ) {
            for m in r.step(&mut Air::Own(&mut g), level, due) {
                kinds[match (m[9], m[10]) { (LEVEL, _) => 0, (DOWN, BROADCAST) => 1, _ => 2 }] += 1;
            }
        }
        // In 2166 frames.
        assert_eq!(kinds, [21, 43, 86]);
        let gone = r.step(&mut Air::Own(&mut g), None, 11 * CPU_HZ);
        assert_eq!((gone.len(), gone[0][9], r.due(&Air::Own(&mut g))), (1, LOST, None));
    }

    #[test]
    fn a_speech_channel_for_signalling() {
        let (mut r, mut g) = (Radio::default(), Gsm::new(""));
        ask(&mut r, &mut g, Some(-60), 0, TUNE, &tune([0x2f, FAST, 0, 0]));
        assert!(r.speaking());
    }

    #[test]
    fn requests_keep_their_distance() {
        assert_eq!(turn(51_000, &[0, 0, 5, 0x49, 0, 0]), 51_014);
        // From frame 65,600 (64 more than 65,536) on, the third turn.
        assert_eq!(turn(65_500, &[0, 1, 5, 2, 0, 64]), 65_602);
        assert_eq!(turn(51_000, &[0, 1, 5, 0, 0, 0]), 51_014);
        assert_eq!(turn(51_000, &[0, 1]), 51_014);
    }

    #[test]
    fn a_phone_follows_the_network_outside() {
        let packet = |frame| Packet { frame, channel: 33, slot: 0, sub: 0, part: Part::Broadcast, data: vec![7; 23] };
        let (mut r, mut o, now, level) = (Radio::default(), Outside::new(), 100 * CPU_HZ, Some(-60));
        let find = message(FIND, &[3, 5, 0, 33]);
        assert_eq!(r.receive(&find, &mut Air::Outside(&mut o), level, now)[0].1[9], NOT_FOUND);
        o.heard(packet(1000));
        assert_eq!(r.receive(&find, &mut Air::Outside(&mut o), None, now)[0].1[9], NOT_FOUND);
        assert_eq!(r.receive(&find, &mut Air::Outside(&mut o), level, now)[0].1[9], FOUND);
        r.receive(&message(TUNE, &tune([BROADCAST, BROADCAST, 0, 0])), &mut Air::Outside(&mut o), level, now);
        // It never gets ahead, and is given what was sent with the right numbers.
        let (mut at, mut blocks) = (now, Vec::new());
        for i in 1..=20 {
            o.heard(packet(1000 + 10 * i));
            while let Some(more) = r.leash(&mut o, at).filter(|more| *more > 0) {
                at += more;
                blocks.extend(r.step(&mut Air::Outside(&mut o), level, at));
            }
            assert_eq!(r.frame_at(at) - cell::FRAMES, 1000 + 10 * i);
        }
        assert_eq!(blocks.len(), 19);
        assert_eq!((&blocks[0][9..12], &blocks[0][13..18]), (&[DOWN, BROADCAST, cell::COLOUR][..], &[0, 3, 0xf2, 0, 33][..]));
        // Saved, it goes on with our network, which it has to find first.
        let (mut saved, mut g) = (Vec::new(), Gsm::new("Emulator"));
        r.save(&mut saved);
        let mut r: Radio = crate::state::read(&mut &saved[..]).unwrap();
        assert_eq!(r.step(&mut Air::Own(&mut g), level, at + CPU_HZ)[0][9], LOST);
        assert_eq!(r.due(&Air::Own(&mut g)), None);
    }

    #[test]
    fn broken_messages_are_harmless() {
        for resource in [GSM, WIDEBAND] {
            for id in 0..=255 {
                for length in 0..60 {
                    let mut m = message(id, &[0xff; 50]);
                    m[3] = resource;
                    m.truncate(length);
                    let (mut r, mut g) = (Radio::default(), Gsm::new(""));
                    r.receive(&m, &mut Air::Own(&mut g), Some(-60), 0);
                    r.step(&mut Air::Own(&mut g), Some(-60), CPU_HZ / 2);
                }
            }
        }
    }
}

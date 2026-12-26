//! Stand-in for the DSP's work on GSM: it finds the cell, keeps the time of its frames, and passes blocks
//! between the phone's own software and the network in `gsm`. There is no radio, and no speech.
//! See `docs/radio-study.md` for the messages.

use super::{CPU_HZ, DEVICE, MCU, MEDIUM};
use crate::gsm::{cell, Block, Gsm, Way};
use crate::state::{numbered, state};

/// Phonet resources of the two radios, and the objects that listen to them.
pub const GSM: u8 = 0xf0;
pub const WIDEBAND: u8 = 0xed;
const GSM_OBJECT: u8 = 0x03;
const WIDEBAND_OBJECT: u8 = 0x86;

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
/// The level is told once in so many frames, in this one.
const LEVEL_EVERY: u64 = 104;
const LEVEL_AT: u64 = 7;

numbered!(
    /// What the phone listens to.
    Tuned { Nothing, Cell, Small, Speech }
);

#[derive(Default)]
pub struct Radio {
    tuned: Tuned,
    /// The next frame whose end matters.
    next: u64,
    measuring: bool,
}
state!(Radio { tuned, next, measuring });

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

fn wide_message(contents: &[u8]) -> Vec<u8> {
    let [high, low] = (3 + contents.len() as u16).to_be_bytes();
    [&[MEDIUM, MCU, DEVICE, WIDEBAND, high, low, WIDEBAND_OBJECT, 0, 0][..], contents].concat()
}

/// A block whose first frame was this one.
fn block(kind: u8, first: u64, data: &[u8]) -> Vec<u8> {
    let ([a, b, c], [high, low]) = (frame_bytes(first), cell::CHANNEL.to_be_bytes());
    message(DOWN, &[&[kind, cell::COLOUR, 0, a, b, c, high, low, 0, 0], data].concat())
}

impl Radio {
    /// When the next frame that matters ends.
    pub fn due(&self) -> Option<u64> {
        (self.tuned != Tuned::Nothing).then(|| end(self.next))
    }

    /// What happens on the phone's channel up to now. `level` is that of the cell in dBm, if there is one.
    pub fn step(&mut self, gsm: &mut Gsm, level: Option<i8>, now: u64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while self.due().is_some_and(|due| due <= now) {
            match level {
                Some(level) => self.frame(gsm, level, now, &mut out),
                None if self.tuned == Tuned::Cell => {
                    gsm.lost();
                    *self = Radio::default();
                    out.push(message(LOST, &[0; 4]));
                    break;
                }
                // On a channel of its own, the phone counts unreadable blocks.
                None => {
                    gsm.lost();
                    self.silence(&mut out);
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
            }
    }

    fn frame(&mut self, gsm: &mut Gsm, level: i8, now: u64, out: &mut Vec<Vec<u8>>) {
        let (at, first) = (self.next, self.next.saturating_sub(3));
        if self.measuring && at % LEVEL_EVERY == LEVEL_AT {
            out.push(message(LEVEL, &[0, 0, level as u8, level as u8, 0, 0, 0, 0, 0, 0]));
        }
        let mut pass = |kind, data: Option<Block>| out.extend(data.map(|d| block(kind, first, &d)));
        let ready = |kind| message(READY, &[kind, 0]);
        let round = at / ROUND;
        match (self.tuned, at % ROUND, at % FRAMES) {
            (Tuned::Cell, 5, _) => pass(BROADCAST, Some(cell::broadcast(round))),
            (Tuned::Cell, 15 | 19, _) => pass(COMMON, Some(gsm.common(first, now))),
            (Tuned::Small, 25, _) => pass(SMALL, gsm.down(Way::Small, now)),
            (Tuned::Small, 45, _) if round % 2 == 0 => pass(SLOW, gsm.down(Way::Slow, now)),
            (Tuned::Small, 36, _) => out.push(ready(SMALL)),
            (Tuned::Small, 0, _) if round % 2 == 0 => out.push(ready(SLOW)),
            (Tuned::Speech, _, 5 | 18) => pass(FAST, gsm.down(Way::Fast, now)),
            (Tuned::Speech, _, 12) => out.push(ready(FAST)),
            (Tuned::Speech, _, 25) => match at / FRAMES % 4 {
                1 => pass(SLOW, gsm.down(Way::Slow, now)),
                3 => out.push(ready(SLOW)),
                _ => {}
            },
            _ => {}
        }
    }

    /// What a phone on a channel of its own gets without a network.
    fn silence(&self, out: &mut Vec<Vec<u8>>) {
        let (at, first) = (self.next, self.next.saturating_sub(3));
        if self.measuring && at % LEVEL_EVERY == LEVEL_AT {
            out.push(message(LEVEL, &[0, 0, NOISE as u8, NOISE as u8, 0, 0, 0, 0, 0, 0]));
        }
        let slow = match self.tuned {
            Tuned::Speech => at % (4 * FRAMES) == 2 * FRAMES - 1,
            _ => at % (2 * ROUND) == 45,
        };
        if slow {
            let mut block = block(SLOW, first, &[0; 23]);
            block[UNREADABLE] = 1;
            out.push(block);
        }
    }

    /// Whether a message is for the radio.
    pub fn takes(message: &[u8]) -> bool {
        matches!(message.get(3), Some(&(GSM | WIDEBAND)))
    }

    /// A message from the phone, and the answers with the time each comes.
    pub fn receive(&mut self, m: &[u8], gsm: &mut Gsm, level: Option<i8>, now: u64) -> Messages {
        let (Some(&resource), Some(&id)) = (m.get(3), m.get(9)) else { return Vec::new() };
        let contents = &m[10..];
        let b = |i: usize| contents.get(i).copied().unwrap_or(0);
        if resource == WIDEBAND {
            return match id {
                WIDE_LOOK => vec![(now + LOOKING, wide_message(&[WIDE_NOTHING, 0]))],
                WIDE_OFF => {
                    let done = if b(1) == FOR_GSM { GSM_INSTEAD } else { WIDE_IS_OFF };
                    vec![(now + CPU_HZ / 100, wide_message(&[done, 0, 0, 0, 0, 0, 0, 0]))]
                }
                _ => Vec::new(),
            };
        }
        let at = frame(now);
        match id {
            LOOK | LOOK_AGAIN => vec![(now + LOOKING, message(SEEN, &seen(b(0), level)))],
            FIND | FIND_AGAIN => {
                let channels: Vec<u16> = contents.get(2..).unwrap_or_default().chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                if level.is_none() || !channels.contains(&cell::CHANNEL) {
                    return vec![(now + LOOKING, message(NOT_FOUND, &[0, 0, 0, 0, b(2), b(3), 0, 0]))];
                }
                // A beacon to find the frequency by comes five times in a round, and what tells the
                // time in the frame after it.
                let first = (at + 4..).find(|f| f % ROUND < 50 && f % ROUND % 10 == 0).unwrap();
                let ([x, y, z], [high, low]) = (frame_bytes(first), cell::CHANNEL.to_be_bytes());
                vec![
                    (end(first), message(FOUND, &[0, x, y, z, high, low, 0, 0])),
                    (end(first + 1), block(BEACON, first + 1, &cell::beacon(first + 1))),
                ]
            }
            TUNE => {
                let kinds = contents.get(6..10).unwrap_or_default();
                let tuned = if kinds.contains(&SPEECH) {
                    Tuned::Speech
                } else if kinds.contains(&SMALL) {
                    Tuned::Small
                } else if kinds.iter().any(|k| *k != 0) {
                    Tuned::Cell
                } else {
                    Tuned::Nothing
                };
                if self.tuned != tuned {
                    self.tuned = tuned;
                    self.next = at + 2;
                }
                self.measuring &= tuned != Tuned::Nothing;
                vec![(end(at + 1), message(TUNED, &[b(12) >> 6 & 1, 0, 0, 0]))]
            }
            KEEP_TIME | KEPT_TIME => {
                *self = Radio::default();
                vec![(now + CPU_HZ / 100, message(if id == KEEP_TIME { TIME_KEPT } else { TIME_LEFT }, &[0; 4]))]
            }
            MEASURE => {
                self.measuring = true;
                Vec::new()
            }
            ACCESS => {
                // Not every frame is for asking.
                let sent = (at + 6..).find(|f| (14..=36).contains(&(f % ROUND))).unwrap();
                if level.is_some() {
                    gsm.access(b(2), sent);
                }
                let [x, y, z] = frame_bytes(sent);
                vec![(end(sent), message(ASKED, &[b(2), x, y, z, 0, 0]))]
            }
            UP => {
                let way = match b(1) {
                    SLOW => Way::Slow,
                    SMALL => Way::Small,
                    _ => Way::Fast,
                };
                if let Some(data) = contents.get(4..).filter(|_| level.is_some()) {
                    gsm.up(way, &data[..data.len().min(23)], now);
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

/// What is on the air in these bands, strongest first.
fn seen(bands: u8, level: Option<i8>) -> Vec<u8> {
    let low = bands & LOW_BAND != 0;
    let ours = level.filter(|_| low).map(|level| (cell::CHANNEL, level));
    let others = (if low { 1 } else { 128 }..).filter(|c| *c != cell::CHANNEL).map(|c| (c, NOISE));
    let list = ours.into_iter().chain(others).take(LOOKED_AT);
    [0, bands << 4].into_iter().chain(list.flat_map(|(channel, level)| [(channel >> 8) as u8, channel as u8, 0, level as u8])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(radio: &mut Radio, gsm: &mut Gsm, level: Option<i8>, now: u64, id: u8, contents: &[u8]) -> Messages {
        radio.receive(&message(id, contents), gsm, level, now)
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

        assert_eq!(r.due(), None);
        assert_eq!(ask(&mut r, &mut g, level, 0, TUNE, &tune([BROADCAST, BROADCAST, 0, 0]))[0].1[10], 1);
        ask(&mut r, &mut g, level, 0, MEASURE, &[]);
        let mut kinds = [0; 3];
        while let Some(due) = r.due().filter(|due| *due < 10 * CPU_HZ) {
            for m in r.step(&mut g, level, due) {
                kinds[match (m[9], m[10]) { (LEVEL, _) => 0, (DOWN, BROADCAST) => 1, _ => 2 }] += 1;
            }
        }
        // In 2166 frames.
        assert_eq!(kinds, [21, 43, 86]);
        let gone = r.step(&mut g, None, 11 * CPU_HZ);
        assert_eq!((gone.len(), gone[0][9], r.due()), (1, LOST, None));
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
                    r.receive(&m, &mut g, Some(-60), 0);
                    r.step(&mut g, Some(-60), CPU_HZ / 2);
                }
            }
        }
    }
}

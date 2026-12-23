//! A standard SD memory card of up to 2 GB, following the SD physical layer specification 2.00.
//!
//! What is stored on it (`Card`) belongs to the user's files and is kept apart from the phone; how
//! far the phone has got in talking to it (`Session`) is part of the saved phone.

use std::collections::{BTreeSet, VecDeque};

pub const BLOCK: usize = 512;
/// Contents are held, and stored by the front ends, in pieces of this size.
pub const CHUNK: usize = 64 * 1024;
pub const MAX_BYTES: u64 = 2 << 30;

/// The contents. Chunks that hold only zeros take no memory.
pub struct Card {
    chunks: Vec<Option<Box<[u8]>>>,
    blocks: u32,
    changed: BTreeSet<u32>,
}

impl Card {
    /// A card full of zeros. The size is rounded down to what a card can announce.
    pub fn new(bytes: u64) -> Result<Card, String> {
        if bytes < 1 << 20 || bytes > MAX_BYTES {
            return Err("a card holds between 1 MB and 2 GB".into());
        }
        let (length, mult, size) = geometry(bytes);
        let bytes = (size as u64) << (mult + 2 + length);
        let chunks = (0..bytes.div_ceil(CHUNK as u64)).map(|_| None).collect();
        Ok(Card { chunks, blocks: (bytes / BLOCK as u64) as u32, changed: BTreeSet::new() })
    }

    pub fn blocks(&self) -> u32 {
        self.blocks
    }

    pub fn bytes(&self) -> u64 {
        self.blocks as u64 * BLOCK as u64
    }

    pub fn read(&self, at: u64, out: &mut [u8]) {
        let mut done = 0;
        while done < out.len() {
            let (chunk, offset) = ((at as usize + done) / CHUNK, (at as usize + done) % CHUNK);
            let n = (CHUNK - offset).min(out.len() - done);
            match self.chunks.get(chunk) {
                Some(Some(c)) => out[done..done + n].copy_from_slice(&c[offset..offset + n]),
                _ => out[done..done + n].fill(0),
            }
            done += n;
        }
    }

    /// Anything past the end is lost.
    pub fn write(&mut self, at: u64, data: &[u8]) {
        let mut done = 0;
        while done < data.len() {
            let (chunk, offset) = ((at as usize + done) / CHUNK, (at as usize + done) % CHUNK);
            let n = (CHUNK - offset).min(data.len() - done);
            let Some(slot) = self.chunks.get_mut(chunk) else { return };
            let part = &data[done..done + n];
            if slot.is_some() || part.iter().any(|b| *b != 0) {
                slot.get_or_insert_with(|| vec![0; CHUNK].into())[offset..offset + n].copy_from_slice(part);
                self.changed.insert(chunk as u32);
            }
            done += n;
        }
    }

    pub fn chunks(&self) -> u32 {
        self.chunks.len() as u32
    }

    /// `None` stands for zeros.
    pub fn chunk(&self, chunk: u32) -> Option<&[u8]> {
        self.chunks.get(chunk as usize)?.as_deref()
    }

    /// A number that stands for the size and contents.
    pub fn fingerprint(&self) -> u64 {
        let mix = |hash: u64, v: u64| (hash ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
        let used = self.chunks.iter().enumerate().filter_map(|(i, c)| Some((i, c.as_ref()?)));
        // Whether a chunk of zeros takes memory makes no difference.
        let used = used.filter(|(_, c)| c.iter().any(|b| *b != 0));
        used.fold(mix(0, self.bytes()), |hash, (i, c)| {
            c.chunks_exact(8).fold(mix(hash, i as u64), |hash, v| mix(hash, u64::from_le_bytes(v.try_into().unwrap())))
        })
    }

    /// Chunks written since the last call.
    pub fn take_changed(&mut self) -> BTreeSet<u32> {
        std::mem::take(&mut self.changed)
    }
}

impl Card {
    /// Take back what `take_changed` gave, when it could not be stored.
    pub fn mark_changed(&mut self, chunks: BTreeSet<u32>) {
        self.changed.extend(chunks);
    }
}

/// READ_BL_LEN, C_SIZE_MULT and C_SIZE + 1 for the largest card that fits in this many bytes.
fn geometry(bytes: u64) -> (u32, u32, u32) {
    let length = if bytes > 1 << 30 { 10 } else { 9 };
    let mult = (0..7).find(|m| bytes >> (m + 2 + length) <= 4096).unwrap_or(7);
    (length, mult, (bytes >> (mult + 2 + length)).min(4096) as u32)
}

/// What a command leads to.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// No response: the command is unknown, or asks for none.
    Silence,
    Short(u32),
    /// 128 bits, most significant word first.
    Long([u32; 4]),
}

// Bits of the card status.
const OUT_OF_RANGE: u32 = 1 << 31;
const ADDRESS_ERROR: u32 = 1 << 30;
const BLOCK_LENGTH_ERROR: u32 = 1 << 29;
const ERASE_SEQUENCE_ERROR: u32 = 1 << 28;
const ILLEGAL_COMMAND: u32 = 1 << 22;
const READY_FOR_DATA: u32 = 1 << 8;
const APP_COMMAND: u32 = 1 << 5;

// States, as in the card status.
const IDLE: u8 = 0;
const READY: u8 = 1;
const IDENTIFICATION: u8 = 2;
const STANDBY: u8 = 3;
const TRANSFER: u8 = 4;
const DATA: u8 = 5;
const RECEIVE: u8 = 6;

const ADDRESS: u16 = 0xb50e;

/// The protocol side of the card.
#[derive(Default)]
pub struct Session {
    state: u8,
    address: u16,
    /// The next command is an application command.
    app: bool,
    errors: u32,
    block_length: u32,
    four_bits: bool,
    erase: (u32, u32),
    /// Where block reads and writes go on, and whether they do after the first block.
    at: u32,
    multiple: bool,
    /// Data on its way out.
    out: VecDeque<u8>,
}

impl Session {
    pub fn command(&mut self, card: &mut Card, index: u32, argument: u32) -> Answer {
        let app = std::mem::take(&mut self.app);
        let answer = if app { self.application(card, index, argument) } else { None };
        match answer.or_else(|| self.standard(card, index, argument)) {
            Some(answer) => answer,
            None => {
                self.errors |= ILLEGAL_COMMAND;
                Answer::Silence
            }
        }
    }

    /// The status, as it was when the command arrived.
    fn status(&mut self, state: u8) -> Answer {
        let app = if self.app { APP_COMMAND } else { 0 };
        Answer::Short(std::mem::take(&mut self.errors) | (state as u32) << 9 | READY_FOR_DATA | app)
    }

    fn send(&mut self, data: &[u8]) {
        self.out = data.iter().copied().collect();
        self.state = DATA;
        self.multiple = false;
    }

    /// Commands after CMD55.
    fn application(&mut self, card: &Card, index: u32, argument: u32) -> Option<Answer> {
        let state = self.state;
        match (index, state) {
            (41, IDLE) => {
                self.state = READY;
                return Some(Answer::Short(0x80ff_8000));
            }
            (6, TRANSFER) => self.four_bits = argument & 3 == 2,
            (13, TRANSFER) => {
                let mut status = [0; 64];
                status[0] = if self.four_bits { 0x80 } else { 0 };
                self.send(&status);
            }
            // SCR: specification 2.00, one and four data lines.
            (51, TRANSFER) => self.send(&[0x02, 0x05, 0, 0, 0, 0, 0, 0]),
            (22, TRANSFER) => self.send(&[0; 4]),
            (23 | 42, TRANSFER) => {}
            _ => return None,
        }
        let _ = card;
        self.app = true;
        let answer = self.status(state);
        self.app = false;
        Some(answer)
    }

    fn standard(&mut self, card: &mut Card, index: u32, argument: u32) -> Option<Answer> {
        let state = self.state;
        let addressed = argument >> 16 == self.address as u32;
        match (index, state) {
            (0, _) => {
                *self = Session { block_length: BLOCK as u32, ..Default::default() };
                return Some(Answer::Silence);
            }
            (8, IDLE) => return Some(Answer::Short(argument & 0xfff)),
            (55, _) if addressed => self.app = true,
            (2, READY) => {
                self.state = IDENTIFICATION;
                return Some(Answer::Long(identity()));
            }
            (3, IDENTIFICATION | STANDBY) => {
                self.state = STANDBY;
                self.address = ADDRESS;
                let status = (state as u32) << 9 | READY_FOR_DATA;
                return Some(Answer::Short((ADDRESS as u32) << 16 | status));
            }
            (9, STANDBY) if addressed => return Some(Answer::Long(description(card))),
            (10, STANDBY) if addressed => return Some(Answer::Long(identity())),
            (7, STANDBY) if addressed => self.state = TRANSFER,
            (7, TRANSFER | DATA) if !addressed => {
                self.state = STANDBY;
                return Some(Answer::Silence);
            }
            (13, STANDBY..) if addressed => {}
            (12, DATA | RECEIVE) => {
                self.state = TRANSFER;
                self.out.clear();
            }
            (16, TRANSFER) if (1..=BLOCK as u32).contains(&argument) => self.block_length = argument,
            (16, TRANSFER) => self.errors |= BLOCK_LENGTH_ERROR,
            (6, TRANSFER) => {
                // Only the default function in every group.
                let mut status = [0u8; 64];
                status[1] = 100;
                (0..6).for_each(|group| status[2 + group * 2..][..2].copy_from_slice(&[0x80, 0x01]));
                for group in 0..6 {
                    let wanted = argument >> (group * 4) & 15;
                    let chosen = if wanted == 0 || wanted == 15 { 0 } else { 15 };
                    status[16 - group / 2] |= chosen << (group % 2 * 4);
                }
                self.send(&status);
            }
            (17 | 18 | 24 | 25, TRANSFER) => {
                let reading = index < 24;
                let length = if reading { self.block_length } else { BLOCK as u32 };
                if argument as u64 >= card.bytes() {
                    self.errors |= OUT_OF_RANGE;
                } else if argument % length != 0 && argument as usize % BLOCK + length as usize > BLOCK {
                    self.errors |= ADDRESS_ERROR;
                } else {
                    self.at = argument;
                    self.multiple = index & 1 == 0 && reading || index == 25;
                    self.state = if reading { DATA } else { RECEIVE };
                    self.out.clear();
                    if reading {
                        self.load(card);
                    }
                }
            }
            (32, TRANSFER) => self.erase.0 = argument,
            (33, TRANSFER) => self.erase.1 = argument,
            (38, TRANSFER) if self.erase.0 <= self.erase.1 && (self.erase.1 as u64) < card.bytes() => {
                let first = self.erase.0 as usize / BLOCK;
                for block in first..=self.erase.1 as usize / BLOCK {
                    card.write((block * BLOCK) as u64, &[0; BLOCK]);
                }
                self.erase = (0, 0);
            }
            (38, TRANSFER) => self.errors |= ERASE_SEQUENCE_ERROR,
            _ => return None,
        }
        Some(self.status(state))
    }

    /// Fetch the next block to send.
    fn load(&mut self, card: &Card) {
        if self.at as u64 >= card.bytes() {
            self.errors |= OUT_OF_RANGE;
            return;
        }
        let mut block = vec![0; self.block_length as usize];
        card.read(self.at as u64, &mut block);
        self.out.extend(block);
        self.at = self.at.saturating_add(self.block_length);
    }

    /// The next byte the card sends, if it is sending.
    pub fn send_byte(&mut self, card: &Card) -> Option<u8> {
        if self.state != DATA {
            return None;
        }
        if self.out.is_empty() && self.multiple {
            self.load(card);
        }
        let byte = self.out.pop_front();
        if self.out.is_empty() && !self.multiple {
            self.state = TRANSFER;
        }
        byte
    }

    /// Whether the card takes data now.
    pub fn receiving(&self) -> bool {
        self.state == RECEIVE
    }

    /// Whether the card has data to send.
    pub fn sending(&self) -> bool {
        self.state == DATA
    }

    /// A whole block from the phone.
    pub fn receive(&mut self, card: &mut Card, block: &[u8]) {
        if self.at as u64 >= card.bytes() {
            self.errors |= OUT_OF_RANGE;
        } else {
            card.write(self.at as u64, block);
            self.at = self.at.saturating_add(BLOCK as u32);
        }
        if !self.multiple {
            self.state = TRANSFER;
        }
    }
}

crate::state::state!(Session {
    state, address, app, errors, block_length, four_bits, erase, at, multiple, out
});

/// Add the checksum and end bit to a 128-bit register, and split it.
fn register(v: u128) -> [u32; 4] {
    let v = v & !0xff;
    let mut crc = 0u8;
    for bit in (8..128).rev() {
        let top = crc >> 6 & 1 ^ (v >> bit & 1) as u8;
        crc = crc << 1 & 0x7f ^ if top != 0 { 0x09 } else { 0 };
    }
    let v = v | (crc as u128) << 1 | 1;
    [96, 64, 32, 0].map(|shift| (v >> shift) as u32)
}

/// CID. An invented maker and serial number.
fn identity() -> [u32; 4] {
    let mut v = 0u128;
    for byte in *b"\0BBBB5SD\x10" {
        v = v << 8 | byte as u128;
    }
    v = v << 32 | 0xb5;
    // October 2007.
    v = v << 16 | 0x07a;
    register(v << 8)
}

/// CSD, version 1.0.
fn description(card: &Card) -> [u32; 4] {
    let (length, mult, size) = geometry(card.bytes());
    let fields = [
        (112, 0x26),       // access time 1.5 ms
        (96, 0x32),        // 25 MHz
        (84, 0x535),       // command classes: basic, read, write, erase, application, switch
        (80, length),      // read block length
        (79, 1),           // partial reads
        (62, size - 1),    // C_SIZE
        (50, 0xb6d),       // supply currents
        (47, mult),        // C_SIZE_MULT
        (46, 1),           // single blocks can be erased
        (39, 0x7f),        // erase sector size
        (26, 2),           // writing takes four times as long as reading
        (22, length),      // write block length
    ];
    register(fields.iter().fold(0, |v, &(at, f)| v | (f as u128) << at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_follow_contents() {
        let mut card = Card::new(4 << 20).unwrap();
        let empty = card.fingerprint();
        card.write(CHUNK as u64 + 5, &[7]);
        let one = card.fingerprint();
        card.write(CHUNK as u64 + 5, &[0]);
        assert!(one != empty && card.fingerprint() == empty);
        card.write(5, &[7]);
        assert!(card.fingerprint() != one, "the place counts too");
        assert!(Card::new(8 << 20).unwrap().fingerprint() != empty);
    }

    #[test]
    fn sizes_survive_the_trip_through_the_description() {
        for mb in [1u64, 16, 64, 100, 256, 1000, 1024, 2048] {
            let card = Card::new(mb << 20).unwrap();
            assert_eq!(card.bytes(), mb << 20, "{mb} MB");
            let v = description(&card).iter().fold(0u128, |v, w| v << 32 | *w as u128);
            let field = |hi: u32, lo: u32| (v >> lo) as u64 & ((1 << (hi - lo + 1)) - 1);
            assert_eq!((field(73, 62) + 1) << (field(49, 47) + 2 + field(83, 80)), mb << 20);
        }
        assert!(Card::new(3 << 30).is_err());
    }

    #[test]
    fn checksum_matches_the_published_example() {
        // CMD0 is 40 00 00 00 00 with checksum 4a; CRC-7 ignores leading zeros.
        assert_eq!(register(0x40_0000_0000 << 8)[3] & 0xff, 0x95);
    }

    #[test]
    fn chunks_hold_only_what_was_written() {
        let mut card = Card::new(1 << 20).unwrap();
        card.write(5, &[0; 100]);
        assert!(card.take_changed().is_empty());
        card.write(CHUNK as u64 - 1, &[1, 2]);
        assert_eq!(card.take_changed().into_iter().collect::<Vec<_>>(), [0, 1]);
        let mut back = [9; 4];
        card.read(CHUNK as u64 - 2, &mut back);
        assert_eq!(back, [0, 1, 2, 0]);
        assert!(card.chunk(2).is_none());
    }
}

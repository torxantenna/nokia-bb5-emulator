//! MMC/SD controller at 0x20032700, register-compatible with the one in TI's OMAP1 parts, and the
//! card slot.

use super::sd::{Answer, Card, Session, BLOCK};
use super::timer::CPU_HZ;
use std::collections::VecDeque;

pub const BASE: u32 = 0x2003_2700;
/// Data port, where DMA transfers for the card start or end.
pub const PORT: u32 = BASE + DATA;
/// Interrupt source.
pub const SOURCE: usize = 0x8b;

const COMMAND: u32 = 0x00;
const ARGUMENT_LOW: u32 = 0x04;
const ARGUMENT_HIGH: u32 = 0x08;
const STAT: u32 = 0x10;
const ENABLE: u32 = 0x14;
const DATA: u32 = 0x20;
const BLOCK_LENGTH: u32 = 0x24;
const BLOCK_COUNT: u32 = 0x28;
const BUFFER: u32 = 0x2c;
const CONTROL: u32 = 0x64;
const RESPONSES: u32 = 0x40;

const END_OF_COMMAND: u32 = 1;
const BLOCKS_DONE: u32 = 1 << 3;
const END_OF_BUSY: u32 = 1 << 4;
const DATA_TIMEOUT: u32 = 1 << 5;
const COMMAND_TIMEOUT: u32 = 1 << 7;
const ALMOST_FULL: u32 = 1 << 10;
const ALMOST_EMPTY: u32 = 1 << 11;

/// Fields of the command register: response type, zero for none; data transfer; its direction.
const RESPONSE: u32 = 7 << 8;
const WITH_DATA: u32 = 3 << 12;
const FROM_CARD: u32 = 1 << 15;

const RECEIVE_BY_DMA: u32 = 1 << 15;
const SEND_BY_DMA: u32 = 1 << 7;

/// Rough card speeds: 10 MB/s on the wires, 0.2 ms to find or to store data.
const CYCLES_PER_BYTE: u64 = CPU_HZ / 10_000_000;
const ACCESS: u64 = CPU_HZ / 5000;

#[derive(Default)]
pub struct Mmc {
    regs: [u32; 0x1c],
    session: Session,
    /// Bytes of the running data transfer that have not passed the FIFO.
    left: u32,
    reading: bool,
    /// Bytes from the phone that do not fill a block yet.
    block: Vec<u8>,
    /// Status bits to come, in order.
    events: VecDeque<(u64, u32)>,
    pub card: Option<Card>,
    pub commands: u64,
    /// Report each command.
    pub verbose: bool,
}

impl Mmc {
    fn reg(&mut self, offset: u32) -> &mut u32 {
        &mut self.regs[offset as usize / 4]
    }

    fn stat(&self) -> u32 {
        let buffer = self.regs[BUFFER as usize / 4];
        let level = match self.reading {
            _ if self.left == 0 => 0,
            true if buffer & RECEIVE_BY_DMA == 0 && self.left > (buffer >> 8 & 0x1f) * 2 => ALMOST_FULL,
            false if buffer & SEND_BY_DMA == 0 => ALMOST_EMPTY,
            _ => 0,
        };
        self.regs[STAT as usize / 4] | level
    }

    pub fn read(&mut self, offset: u32, now: u64) -> Option<u32> {
        match offset {
            STAT => Some(self.stat()),
            DATA => Some(self.take() | self.take() << 8).inspect(|_| self.passed(now)),
            // Reset done.
            0x68 => Some(1),
            _ => self.regs.get(offset as usize / 4).copied(),
        }
    }

    pub fn write(&mut self, offset: u32, v: u32, now: u64) -> bool {
        match offset {
            STAT => *self.reg(STAT) &= !v,
            COMMAND => {
                *self.reg(COMMAND) = v;
                self.command(v, now);
            }
            DATA => {
                if !self.reading {
                    for byte in [v as u8, (v >> 8) as u8] {
                        self.give(byte);
                    }
                    self.passed(now);
                }
            }
            CONTROL if v & 2 != 0 => {
                self.regs = Default::default();
                (self.left, self.block) = (0, Vec::new());
                self.events.clear();
            }
            _ => match self.regs.get_mut(offset as usize / 4) {
                Some(r) => *r = v,
                None => return false,
            },
        }
        true
    }

    fn command(&mut self, v: u32, now: u64) {
        self.commands += 1;
        let argument = *self.reg(ARGUMENT_HIGH) << 16 | *self.reg(ARGUMENT_LOW) & 0xffff;
        let answer = match &mut self.card {
            Some(card) => self.session.command(card, v & 0x3f, argument),
            None => Answer::Silence,
        };
        if self.verbose {
            eprintln!("  card: CMD{} {argument:08x} -> {answer:x?}", v & 0x3f);
        }
        if v & RESPONSE != 0 && answer == Answer::Silence {
            *self.reg(STAT) |= COMMAND_TIMEOUT;
            return;
        }
        let words = match answer {
            Answer::Silence => [0; 4],
            Answer::Short(v) => [v, 0, 0, 0],
            Answer::Long(v) => v,
        };
        for (i, word) in words.iter().rev().enumerate() {
            *self.reg(RESPONSES + i as u32 * 8) = word & 0xffff;
            *self.reg(RESPONSES + i as u32 * 8 + 4) = word >> 16;
        }
        *self.reg(STAT) |= END_OF_COMMAND;
        if v & WITH_DATA == WITH_DATA {
            self.events.clear();
            self.block.clear();
            self.reading = v & FROM_CARD != 0;
            let ready = if self.reading { self.session.sending() } else { self.session.receiving() };
            if ready {
                self.left = (*self.reg(BLOCK_LENGTH) + 1) * (*self.reg(BLOCK_COUNT) + 1);
            } else {
                self.left = 0;
                self.events.push_back((now + 100 * ACCESS, DATA_TIMEOUT));
            }
        } else if !self.session.sending() && !self.session.receiving() {
            self.left = 0;
        }
    }

    /// The next byte from the card; zero when it has no more.
    fn take(&mut self) -> u32 {
        let Some(card) = self.card.as_ref().filter(|_| self.reading && self.left > 0) else { return 0 };
        self.left -= 1;
        self.session.send_byte(card).unwrap_or(0) as u32
    }

    /// A byte for the card.
    fn give(&mut self, byte: u8) {
        let Some(card) = self.card.as_mut().filter(|_| self.left > 0) else { return };
        self.left -= 1;
        self.block.push(byte);
        if self.block.len() == BLOCK {
            self.session.receive(card, &self.block);
            self.block.clear();
        }
    }

    /// After the last byte, say when the transfer is over.
    fn passed(&mut self, now: u64) {
        if self.left > 0 || !self.events.is_empty() || self.regs[STAT as usize / 4] & BLOCKS_DONE != 0 {
            return;
        }
        let bytes = (*self.reg(BLOCK_LENGTH) + 1) * (*self.reg(BLOCK_COUNT) + 1);
        let done = now + ACCESS + bytes as u64 * CYCLES_PER_BYTE;
        self.events.push_back((done, BLOCKS_DONE));
        if !self.reading {
            self.events.push_back((done + ACCESS, END_OF_BUSY));
        }
    }

    /// Whether the running transfer waits for DMA, and if so whether it is from the card.
    pub fn wants_dma(&self) -> Option<bool> {
        let bit = if self.reading { RECEIVE_BY_DMA } else { SEND_BY_DMA };
        (self.left > 0 && self.regs[BUFFER as usize / 4] & bit != 0).then_some(self.reading)
    }

    pub fn due(&self) -> Option<u64> {
        self.events.front().map(|e| e.0)
    }

    pub fn run(&mut self, now: u64) {
        while let Some((_, bits)) = self.events.pop_front_if(|e| e.0 <= now) {
            *self.reg(STAT) |= bits;
        }
    }

    pub fn interrupt(&self) -> bool {
        self.stat() & self.regs[ENABLE as usize / 4] != 0
    }

    /// Put a card in, or take it out. A card starts afresh when it gets power.
    pub fn insert(&mut self, card: Option<Card>) -> Option<Card> {
        self.session = Session::default();
        self.left = 0;
        std::mem::replace(&mut self.card, card)
    }
}

crate::state::state!(Mmc { regs, session, left, reading, block, events } skip { card, commands, verbose });

#[cfg(test)]
mod tests {
    use super::*;

    struct Host(Mmc, u64);

    impl Host {
        /// Returns the short response, or nothing after a timeout.
        fn command(&mut self, v: u32, argument: u32) -> Option<u32> {
            self.0.write(STAT, 0xffff, self.1);
            self.0.write(ARGUMENT_LOW, argument & 0xffff, self.1);
            self.0.write(ARGUMENT_HIGH, argument >> 16, self.1);
            self.0.write(COMMAND, v, self.1);
            let done = self.0.stat() & END_OF_COMMAND != 0;
            done.then(|| self.0.regs[0x5c / 4] << 16 | self.0.regs[0x58 / 4])
        }

        fn wait(&mut self, bit: u32) {
            self.1 = self.0.due().expect("something is coming");
            self.0.run(self.1);
            assert_ne!(self.0.stat() & bit, 0);
        }

        fn size(&mut self, bytes: u32) {
            self.0.write(BLOCK_LENGTH, 511, 0);
            self.0.write(BLOCK_COUNT, bytes / 512 - 1, 0);
        }
    }

    fn ready() -> (Host, u32) {
        let mut h = Host(Mmc::default(), 0);
        h.0.insert(Some(Card::new(16 << 20).unwrap()));
        h.command(0x40, 0);
        assert_eq!(h.command(0x1408, 0x1aa), Some(0x1aa));
        assert_eq!(h.command(0x1341, 0x8001_8000), None, "MMC cards only");
        h.command(0x2137, 0).unwrap();
        assert_eq!(h.command(0x1329, 0x8001_8000), Some(0x80ff_8000));
        h.command(0x1202, 0).unwrap();
        let address = h.command(0x2603, 0).unwrap() & 0xffff_0000;
        h.command(0x2209, address).unwrap();
        assert_eq!(h.command(0x2107, address).unwrap() >> 9 & 15, 3);
        assert_eq!(h.command(0x210d, address).unwrap() >> 9 & 15, 4);
        (h, address)
    }

    #[test]
    fn an_empty_slot_does_not_answer() {
        let mut h = Host(Mmc::default(), 0);
        assert!(h.command(0x40, 0).is_some());
        assert!(h.command(0x2137, 0).is_none());
        assert_ne!(h.0.stat() & COMMAND_TIMEOUT, 0);
    }

    #[test]
    fn blocks_written_come_back() {
        let (mut h, address) = ready();
        h.size(1024);
        h.0.write(ENABLE, ALMOST_EMPTY | BLOCKS_DONE, 0);
        h.command(0x3119, 0x4000).unwrap();
        for i in 0..512u32 {
            assert!(h.0.interrupt());
            h.0.write(DATA, i * 7, h.1);
        }
        assert!(!h.0.interrupt());
        h.wait(BLOCKS_DONE);
        h.wait(END_OF_BUSY);
        assert_eq!(h.command(0x210d, address).unwrap() >> 9 & 15, 6);
        h.command(0x290c, 0).unwrap();

        h.command(0xb112, 0x4000).unwrap();
        assert!((0..512u32).all(|i| h.0.read(DATA, h.1) == Some((i * 7) & 0xffff)));
        h.wait(BLOCKS_DONE);
        h.command(0x290c, 0).unwrap();
        h.size(512);
        h.command(0xb111, 0x4200).unwrap();
        assert_eq!(h.0.read(DATA, h.1), Some(256 * 7));
        assert_eq!(h.0.card.as_mut().unwrap().take_changed().len(), 1);

        h.0.insert(None);
        assert_eq!(h.command(0x210d, address), None);
    }

    #[test]
    fn errors_are_reported() {
        let (mut h, address) = ready();
        h.size(512);
        assert_ne!(h.command(0xb111, 16 << 20).unwrap() & 1 << 31, 0);
        h.wait(DATA_TIMEOUT);
        assert_eq!(h.command(0x213f, 0), None, "unknown command");
        assert_ne!(h.command(0x210d, address).unwrap() & 1 << 22, 0);
        assert_eq!(h.command(0x210d, address).unwrap() & 1 << 22, 0, "reported once");
    }
}

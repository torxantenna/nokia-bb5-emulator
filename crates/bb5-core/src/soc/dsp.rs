//! Behavioural stand-in for the DSP: the "MDI" mailboxes it shares with the MCU, and nothing else.
//! Its code image is never executed.
//!
//! The MCU releases the DSP from reset, the two sides greet each other, and then exchange Phonet
//! messages through two rings of 16 cells. Field meanings come from the firmware's own MDI crash dump
//! ("Cntrs: M2D W/R %d / %d, D2M W/R %d / %d") and its mailbox code.

use std::collections::VecDeque;

use super::timer::CPU_HZ;

/// MCU-to-DSP and DSP-to-MCU rings in on-chip RAM. The first word holds two counters modulo 32: the
/// ring's own write count, and in the upper half the read count of the opposite ring.
const M2D: usize = 0x3800;
const D2M: usize = 0x3c00;
const CELLS: u32 = 16;

/// Doorbells, as bits written by the MCU.
const BELL_MESSAGE: u32 = 0x01;
const BELL_HELLO: u32 = 0x10;

/// Doorbells to the MCU: bit n is interrupt source 0x12 + n.
pub const FIRST_SOURCE: usize = 0x12;
const RING_MESSAGE: u32 = 0x02;
const RING_HELLO: u32 = 0x20;

/// Message kinds, the top byte of a cell's third word.
const KIND_INLINE: u32 = 4;
const KIND_BUFFER: u32 = 6;
const KIND_FREE: u32 = 8;

/// Phonet: the medium number for this link, the MCU's address and the DSP's.
const MEDIUM: u8 = 0x12;
const MCU: u8 = 0x00;
const DEVICE: u8 = 0x7c;
/// Phonet routing resource; message 4 announces a device.
const ROUTER: u8 = 0xd0;
const ANNOUNCE: u8 = 4;
/// Ping. The MCU sends one now and then and resets the phone (reason 9) unless the DSP sends one
/// back within 250 ms.
const ALIVE: u8 = 0xda;

/// How long the DSP takes to react to anything.
const LATENCY: u64 = CPU_HZ / 10_000;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Link {
    #[default]
    Reset,
    /// Released from reset; about to ring the MCU.
    Starting,
    Greeted,
    /// Rang a second time; waiting for the first message, which describes the shared memory.
    Configuring,
    Up,
}

#[derive(Default)]
pub struct Dsp {
    link: Link,
    pub due: Option<u64>,
    /// Doorbells rung and not yet acknowledged by the MCU.
    ringing: u32,
    /// Shared memory the DSP may allocate from, as offsets into SDRAM.
    pool: (u32, u32),
    outgoing: VecDeque<[u32; 4]>,
    /// Phonet messages, both ways: cycle, from the MCU, bytes.
    pub log: Vec<(u64, bool, Vec<u8>)>,
}

fn word(ram: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(ram[at..at + 4].try_into().unwrap())
}

fn set_word(ram: &mut [u8], at: usize, v: u32) {
    ram[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

impl Dsp {
    /// Current doorbells to the MCU.
    pub fn ringing(&self) -> u32 {
        self.ringing
    }

    pub fn release(&mut self, now: u64) {
        *self = Dsp { link: Link::Starting, due: Some(now + LATENCY), log: std::mem::take(&mut self.log), ..Default::default() };
    }

    /// The MCU rings.
    pub fn bell(&mut self, bits: u32, now: u64) {
        let expected = match self.link {
            Link::Reset | Link::Starting => 0,
            Link::Greeted => BELL_HELLO,
            Link::Configuring => BELL_MESSAGE,
            Link::Up => u32::MAX,
        };
        if bits & expected != 0 {
            self.due.get_or_insert(now + LATENCY);
        }
    }

    pub fn acknowledge(&mut self, bits: u32) {
        self.ringing &= !bits;
    }

    pub fn run(&mut self, now: u64, iram: &mut [u8], sdram: &mut [u8]) {
        self.due = None;
        match self.link {
            Link::Reset => {}
            Link::Starting => {
                self.link = Link::Greeted;
                self.ringing |= RING_HELLO;
            }
            Link::Greeted => {
                self.link = Link::Configuring;
                self.ringing |= RING_HELLO;
            }
            Link::Configuring | Link::Up => {
                while let Some(cell) = self.take(iram) {
                    self.receive(cell, now, sdram);
                }
                self.flush(iram);
            }
        }
    }

    /// Next unread cell of the MCU's ring.
    fn take(&mut self, ram: &mut [u8]) -> Option<[u32; 4]> {
        let (written, counters) = (word(ram, M2D) & 0x1f, word(ram, D2M));
        let read = counters >> 16 & 0x1f;
        if written == read {
            return None;
        }
        let at = M2D + 4 + (read % CELLS) as usize * 16;
        set_word(ram, D2M, counters & 0xffff | ((read + 1) % (2 * CELLS)) << 16);
        Some(std::array::from_fn(|i| word(ram, at + i * 4)))
    }

    fn receive(&mut self, cell: [u32; 4], now: u64, sdram: &[u8]) {
        if self.link == Link::Configuring {
            self.link = Link::Up;
            // Pool size, a byte order mark, version bits, pool offset.
            self.pool = (cell[3], cell[0]);
            self.send(&[MEDIUM, MCU, DEVICE, ROUTER, 0, 4, ANNOUNCE, 4, 0, 0], now);
            return;
        }
        match cell[2] >> 24 & 0xf {
            KIND_INLINE => {
                let mut bytes: Vec<u8> = cell.iter().enumerate().flat_map(|(i, w)| w.to_le_bytes().into_iter().take(if i == 2 { 2 } else { 4 })).collect();
                let length = 6 + u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
                bytes.truncate(length);
                self.message(bytes, now);
            }
            KIND_BUFFER => {
                let at = cell[3] as usize;
                let length = sdram.get(at + 4..at + 6).map_or(0, |b| 6 + u16::from_be_bytes([b[0], b[1]]) as usize);
                self.message(sdram.get(at..at + length).unwrap_or_default().to_vec(), now);
                // Hand the buffer back.
                self.outgoing.push_back([cell[3], 0, KIND_FREE << 24 | 2 << 16 | 1, 0]);
            }
            // The MCU returns our buffers; the pool is simply reused in order.
            _ => {}
        }
    }

    /// Act on a Phonet message from the MCU.
    fn message(&mut self, bytes: Vec<u8>, now: u64) {
        let resource = bytes.get(3).copied();
        self.log.push((now, true, bytes));
        if resource == Some(ALIVE) {
            self.send(&[MEDIUM, MCU, DEVICE, ALIVE, 0, 4, 0, 0, 0, 0], now);
        }
    }

    /// Queue a Phonet message for the MCU. Only messages that fit in a cell so far.
    pub fn send(&mut self, bytes: &[u8], now: u64) {
        assert!(bytes.len() <= 14, "buffered messages are not implemented");
        self.log.push((now, false, bytes.to_vec()));
        let b = |i: usize| bytes.get(i).copied().unwrap_or(0);
        let w = |i| u32::from_le_bytes([b(i), b(i + 1), b(i + 2), b(i + 3)]);
        self.outgoing.push_back([w(0), w(4), KIND_INLINE << 24 | w(8) & 0xffff, w(10)]);
        self.due.get_or_insert(now + LATENCY);
    }

    fn flush(&mut self, ram: &mut [u8]) {
        loop {
            let counters = word(ram, D2M);
            let (written, read) = (counters & 0x1f, word(ram, M2D) >> 16 & 0x1f);
            if (written + 2 * CELLS - read) % (2 * CELLS) >= CELLS {
                return;
            }
            let Some(cell) = self.outgoing.pop_front() else { return };
            let at = D2M + 4 + (written % CELLS) as usize * 16;
            for (i, w) in cell.into_iter().enumerate() {
                set_word(ram, at + i * 4, w);
            }
            set_word(ram, D2M, counters & 0xffff_0000 | (written + 1) % (2 * CELLS));
            self.ringing |= RING_MESSAGE;
        }
    }
}

//! Behavioural stand-in for the DSP: the "MDI" mailboxes it shares with the MCU, and nothing else.
//! Its code image is never executed.
//!
//! The MCU releases the DSP from reset, the two sides greet each other, and then exchange Phonet
//! messages through two rings of 16 cells. Field meanings come from the firmware's own MDI crash dump
//! ("Cntrs: M2D W/R %d / %d, D2M W/R %d / %d") and its mailbox code.

use crate::gsm::outside::Outside;
use crate::network::Network;
use crate::state::{read, Error, State};
mod audio;
mod radio;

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
/// The MCU's sender can go on: it stops after handing buffers back, and when its ring is full.
const RING_RESUME: u32 = 0x08;
const RING_HELLO: u32 = 0x20;

/// Message kinds, the top byte of a cell's third word. The bit for freed buffers comes with others.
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

/// Audio device; see `audio`.
const AUDIO: u8 = 0xf3;
/// Vibration, a setting (message 0x34) of the audio device: its number, a count of one block, and the
/// block's type and length. An on switch and a signed strength follow, big-endian. The firmware gives
/// full strength to get the motor going, then less, and brakes it with a negative one.
const VIBRATE: [u8; 10] = [0x00, 0x34, 0x00, 0x24, 0x00, 0x01, 0x00, 0x0e, 0x00, 0x08];

/// Buffers for messages to the MCU, used in turn, after the audio rings in shared memory.
const BUFFERS: u32 = 32;
const BUFFER_SIZE: u32 = 0x200;

/// Values the DSP publishes at the start of on-chip RAM, over trap vectors that the MCU leaves there:
/// a version, a count, then for each value its number (upper half), a read-only mark and the value
/// itself. The audio engine reads 2 to 8 when a stream starts. Their meaning is unknown.
const VALUES_VERSION: u32 = 4;
const VALUES: std::ops::RangeInclusive<u32> = 2..=14;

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
    /// Shared memory the DSP may allocate from: offset into SDRAM and size.
    pool: (u32, u32),
    outgoing: VecDeque<[u32; 4]>,
    /// Replies that are not due yet.
    later: Vec<(u64, Vec<u8>)>,
    next_buffer: u32,
    audio: audio::Audio,
    pub network: Network,
    radio: radio::Radio,
    /// A network from outside, in place of ours. Not part of a saved phone.
    pub outside: Option<Outside>,
    /// The phone is shaking.
    pub vibrating: bool,
    /// Phonet messages, both ways: cycle, from the MCU, bytes.
    pub log: Vec<(u64, bool, Vec<u8>)>,
}

fn word(ram: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(ram[at..at + 4].try_into().unwrap())
}

fn set_word(ram: &mut [u8], at: usize, v: u32) {
    ram[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// The network that the phone hears.
fn air<'a>(outside: &'a mut Option<Outside>, network: &'a mut Network) -> radio::Air<'a> {
    match outside {
        Some(outside) => radio::Air::Outside(outside),
        None => radio::Air::Own(&mut network.gsm),
    }
}

impl Dsp {
    /// How long the phone may run until it is as far as the network from outside, if it follows one.
    pub fn leash(&mut self, now: u64) -> Option<u64> {
        self.radio.leash(self.outside.as_mut()?, now)
    }

    /// Current doorbells to the MCU.
    pub fn ringing(&self) -> u32 {
        self.ringing
    }

    pub fn release(&mut self, now: u64) {
        *self = Dsp { link: Link::Starting, due: Some(now + LATENCY), log: std::mem::take(&mut self.log), audio: self.audio.restarted(), network: self.network.restarted(), outside: self.outside.take().map(Outside::restarted), ..Default::default() };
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
            self.wake(now + LATENCY);
        }
    }

    fn wake(&mut self, at: u64) {
        self.due = Some(self.due.map_or(at, |due| due.min(at)));
    }

    /// The phone has a channel with room for speech, as during a call.
    pub fn speaking(&self) -> bool {
        self.radio.speaking()
    }

    /// Whether the phone can be told anything.
    pub fn up(&self) -> bool {
        self.link == Link::Up
    }

    /// Something was done to the network.
    pub fn stir(&mut self, now: u64) {
        self.wake(now);
    }

    /// Take the sound since the last call, silence included: 48 kHz stereo.
    pub fn take_sound(&mut self, now: u64) -> Vec<[i16; 2]> {
        self.audio.take(now)
    }

    /// The phone listens to its microphone.
    pub fn recording(&self, now: u64) -> bool {
        self.link == Link::Up && self.audio.recording(now)
    }

    /// What the microphone heard since the last call: 48 kHz, mono.
    pub fn hear(&mut self, sound: &[i16], now: u64) {
        self.audio.hear(sound, now);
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
                set_word(iram, 0, VALUES_VERSION);
                set_word(iram, 4, VALUES.count() as u32);
                for (i, number) in VALUES.enumerate() {
                    set_word(iram, 8 + i * 8, number << 16 | 1);
                    set_word(iram, 12 + i * 8, 0);
                }
                self.ringing |= RING_HELLO;
            }
            Link::Greeted => {
                self.link = Link::Configuring;
                self.ringing |= RING_HELLO;
            }
            Link::Configuring | Link::Up => {
                let waiting = (word(iram, M2D) & 0x1f) + 2 * CELLS - (word(iram, D2M) >> 16 & 0x1f);
                if waiting % (2 * CELLS) == CELLS {
                    self.ringing |= RING_RESUME;
                }
                while let Some(cell) = self.take(iram) {
                    self.receive(cell, now, sdram);
                }
                let level = self.network.level();
                self.network.gsm.step(now);
                let mut air = air(&mut self.outside, &mut self.network);
                let news = self.radio.step(&mut air, level, now);
                let due = self.radio.due(&air);
                self.later.extend(news.into_iter().map(|m| (now, m)));
                self.network.collect();
                self.audio.record(now, sdram, self.pool.0);
                let (ready, later) = std::mem::take(&mut self.later).into_iter().partition(|(at, _)| *at <= now);
                self.later = later;
                for (_, bytes) in ready {
                    self.send(&bytes, now, sdram);
                }
                self.flush(iram);
                if let Some(at) = self.later.iter().map(|(at, _)| *at).chain(self.network.gsm.due()).chain(due).min() {
                    self.wake(at);
                }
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

    fn receive(&mut self, cell: [u32; 4], now: u64, sdram: &mut [u8]) {
        if self.link == Link::Configuring {
            self.link = Link::Up;
            // Shared memory size, a byte order mark, version bits, shared memory offset.
            self.pool = (cell[3], cell[0]);
            self.send(&[MEDIUM, MCU, DEVICE, ROUTER, 0, 4, ANNOUNCE, 4, 0, 0], now, sdram);
            return;
        }
        match cell[2] >> 24 & 0xf {
            KIND_INLINE => {
                let mut bytes: Vec<u8> = cell.iter().enumerate().flat_map(|(i, w)| w.to_le_bytes().into_iter().take(if i == 2 { 2 } else { 4 })).collect();
                let length = 6 + u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
                bytes.truncate(length);
                self.message(bytes, now, sdram);
            }
            KIND_BUFFER => {
                let at = cell[3] as usize;
                let length = sdram.get(at + 4..at + 6).map_or(0, |b| 6 + u16::from_be_bytes([b[0], b[1]]) as usize);
                self.message(sdram.get(at..at + length).unwrap_or_default().to_vec(), now, sdram);
                // Hand the buffer back.
                self.outgoing.push_back([cell[3], 0, KIND_FREE << 24 | 2 << 16 | 1, 0]);
            }
            // The MCU returns our buffers; they are simply reused in order.
            kind if kind & KIND_FREE != 0 => self.ringing |= RING_RESUME,
            _ => {}
        }
    }

    /// Act on a Phonet message from the MCU.
    fn message(&mut self, bytes: Vec<u8>, now: u64, sdram: &mut [u8]) {
        self.log.push((now, true, bytes.clone()));
        if let Some(&[_, on, high, low]) = bytes.get(6..).and_then(|b| b.strip_prefix(&VIBRATE)) {
            self.vibrating = bytes[3] == AUDIO && on != 0 && i16::from_be_bytes([high, low]) > 0;
        }
        match bytes[..] {
            [_, _, _, radio::GSM | radio::WIDEBAND | radio::PACKETS, ..] => {
                let level = self.network.level();
                let answers = self.radio.receive(&bytes, &mut air(&mut self.outside, &mut self.network), level, now);
                self.later.extend(answers);
                self.wake(now + LATENCY);
            }
            [_, _, _, ALIVE, ..] => self.send(&[MEDIUM, MCU, DEVICE, ALIVE, 0, 4, 0, 0, 0, 0], now, sdram),
            [_, _, _, AUDIO, _, _, object, audio::ENGINE, ref request @ ..] => {
                if let Some((at, body)) = self.audio.request(request, now, sdram, self.pool.0) {
                    let [high, low] = (body.len() as u16 + 2).to_be_bytes();
                    let mut reply = vec![MEDIUM, MCU, DEVICE, AUDIO, high, low, audio::ENGINE, object];
                    reply.extend(body);
                    self.later.push((at, reply));
                }
            }
            _ => {}
        }
    }

    /// Queue a Phonet message for the MCU.
    pub fn send(&mut self, bytes: &[u8], now: u64, sdram: &mut [u8]) {
        self.log.push((now, false, bytes.to_vec()));
        let b = |i: usize| bytes.get(i).copied().unwrap_or(0);
        let w = |i| u32::from_le_bytes([b(i), b(i + 1), b(i + 2), b(i + 3)]);
        let (kind, last) = if bytes.len() <= 14 {
            (KIND_INLINE, w(10))
        } else {
            let at = self.pool.0 + audio::MEMORY + self.next_buffer * BUFFER_SIZE;
            self.next_buffer = (self.next_buffer + 1) % BUFFERS;
            sdram[at as usize..][..bytes.len()].copy_from_slice(bytes);
            (KIND_BUFFER, at)
        };
        self.outgoing.push_back([w(0), w(4), kind << 24 | w(8) & 0xffff, last]);
        self.wake(now + LATENCY);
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
            set_word(ram, D2M, counters & 0xffff_0000 | ((written + 1) % (2 * CELLS)));
            self.ringing |= RING_MESSAGE;
        }
    }
}

impl State for Link {
    fn save(&self, out: &mut Vec<u8>) {
        out.push(*self as u8);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        use Link::*;
        let all = [Reset, Starting, Greeted, Configuring, Up];
        *self = *all.get(read::<u8>(from)? as usize).ok_or(Error::Damaged)?;
        Ok(())
    }
}
crate::state::state!(Dsp { link, due, ringing, pool, outgoing, later, next_buffer, audio, network, radio, vibrating } skip { log, outside });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vibrates_until_braked() {
        let mut dsp = Dsp::default();
        let mut send = |on, strength: i16| {
            let [high, low] = strength.to_be_bytes();
            dsp.message([&[MEDIUM, DEVICE, MCU, AUDIO, 0, 14][..], &VIBRATE, &[0, on, high, low]].concat(), 0, &mut []);
            dsp.vibrating
        };
        assert_eq!([(1, 0x7fff), (1, 0x38eb), (1, -0x7fff), (1, 0), (0, 0)].map(|(on, s)| send(on, s)), [true, true, false, false, false]);
    }
}

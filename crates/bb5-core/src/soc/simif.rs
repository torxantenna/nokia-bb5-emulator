//! SIM card interface at 0x20036000, and the card in its slot.
//!
//! Understood from the firmware's driver alone. It sends and receives through FIFOs of 32 bytes; AVILMA
//! switches the card's supply and has the timer for the waiting times (see `cbus`).

use super::timer::CPU_HZ;
use crate::sim::{Session, Sim};
use std::collections::VecDeque;

pub const BASE: u32 = 0x2003_6000;
/// Interrupt sources: bytes have come, and the bytes to send have gone. Three more report errors on
/// the line, which do not happen here.
pub const RECEIVED: usize = 0x92;
pub const SENT: usize = 0x93;

const EVENTS: u32 = 0x08;
const EVENT_SENT: u32 = 4;
/// Speed: clocks of the card per bit, by the low three bits.
const SPEED: u32 = 0x0c;
const CLOCKS: [u64; 8] = [372, 64, 32, 16, 8, 372, 372, 372];
/// Bits 3 to 5 empty the FIFOs and read zero when that is done.
const FIFO: u32 = 0x10;
const FIFO_RESET: u32 = 0x38;
/// Received bytes, less one, that raise the interrupt.
const THRESHOLD: u32 = 0x14;
const STATUS: u32 = 0x1c;
const ALL_SENT: u32 = 4;
const RECEIVE: u32 = 0x20;
const READ_AT: u32 = 0x24;
const SEND: u32 = 0x28;
const WRITE_AT: u32 = 0x2c;
/// Lines to the card: one register raises them, the other lowers them.
const LINES_ON: u32 = 0x30;
const LINES_OFF: u32 = 0x34;

const DEPTH: usize = 32;
/// The card's clock: the usual quarter of 13 MHz. Assumed.
const CARD_HZ: u64 = 3_250_000;
/// Bits a byte takes on the line, with its pause.
const BITS: u64 = 12;
/// Time the card takes to start and to think about a command. Any within the standard's limits would do.
const START: u64 = CPU_HZ / 100;
const THINK: u64 = CPU_HZ / 2000;

#[derive(Default)]
pub struct SimIf {
    regs: [u32; 16],
    lines: u32,
    powered: bool,
    session: Session,
    sending: VecDeque<u8>,
    /// Cycle at which the first byte of `sending` has gone.
    send_due: Option<u64>,
    received: VecDeque<u8>,
    /// Bytes ever taken from `received`, for the FIFO's read and write positions.
    taken: u32,
    /// On the way from the card, and the cycle at which the first is there.
    coming: VecDeque<u8>,
    come_due: Option<u64>,
    pub sim: Option<Sim>,
    /// Commands the card has answered, for reports.
    pub commands: u64,
    /// Report each exchange.
    pub verbose: bool,
    log: [Vec<u8>; 2],
}

/// What `run` has done.
#[derive(Default)]
pub struct Moved {
    /// A byte passed on the line.
    pub any: bool,
    /// The last byte to send has gone.
    pub sent: bool,
}

impl SimIf {
    fn byte_time(&self) -> u64 {
        BITS * CLOCKS[(self.regs[SPEED as usize / 4] & 7) as usize] * CPU_HZ / CARD_HZ
    }

    pub fn read(&mut self, offset: u32) -> Option<u32> {
        Some(match offset {
            STATUS => if self.sending.is_empty() { ALL_SENT } else { 0 },
            RECEIVE => match self.received.pop_front() {
                Some(byte) => {
                    self.taken = self.taken.wrapping_add(1);
                    byte as u32
                }
                None => 0,
            },
            READ_AT => self.taken % DEPTH as u32,
            WRITE_AT => self.taken.wrapping_add(self.received.len() as u32) % DEPTH as u32,
            _ => *self.regs.get(offset as usize / 4)?,
        })
    }

    pub fn write(&mut self, offset: u32, v: u32, now: u64) -> bool {
        match offset {
            LINES_ON => self.lines |= v,
            LINES_OFF => self.lines &= !v,
            SEND => {
                if self.sending.is_empty() {
                    self.send_due = Some(now + self.byte_time());
                }
                self.sending.push_back(v as u8);
            }
            FIFO => {
                if v & FIFO_RESET != 0 {
                    self.empty();
                }
                self.regs[FIFO as usize / 4] = v & !FIFO_RESET;
            }
            EVENTS => {}
            _ => match self.regs.get_mut(offset as usize / 4) {
                Some(r) => *r = v,
                None => return false,
            },
        }
        true
    }

    /// Whether this write takes back a `SENT` event that was not served.
    pub fn withdraws_sent(offset: u32, v: u32) -> bool {
        offset == EVENTS && v & EVENT_SENT != 0
    }

    fn empty(&mut self) {
        self.sending.clear();
        self.send_due = None;
        self.taken = self.taken.wrapping_add(self.received.len() as u32);
        self.received.clear();
    }

    /// Follow the card's supply. The card answers when it gets power.
    pub fn power(&mut self, on: bool, now: u64) {
        if on == self.powered {
            return;
        }
        self.powered = on;
        self.empty();
        self.coming.clear();
        self.come_due = None;
        if on && self.sim.is_some() {
            self.report();
            self.coming = self.session.reset().into();
            self.come_due = Some(now + START);
        }
    }

    pub fn due(&self) -> Option<u64> {
        self.send_due.into_iter().chain(self.come_due).min()
    }

    pub fn run(&mut self, now: u64) -> Moved {
        let mut moved = Moved::default();
        while let Some(due) = self.send_due.filter(|&due| due <= now) {
            let Some(byte) = self.sending.pop_front() else {
                self.send_due = None;
                break;
            };
            moved.any = true;
            moved.sent = self.sending.is_empty();
            self.send_due = (!moved.sent).then_some(due + self.byte_time());
            if !self.powered {
                continue;
            }
            let Some(sim) = &mut self.sim else { continue };
            let answer = self.session.byte(sim, byte);
            if self.verbose {
                if !self.log[1].is_empty() {
                    self.report();
                }
                self.log[0].push(byte);
            }
            if !answer.is_empty() {
                // A single byte only asks for the rest of the command.
                self.commands += (answer.len() > 1) as u64;
                self.coming.extend(answer);
                self.come_due = Some(due + THINK + self.byte_time());
            }
        }
        while let Some(due) = self.come_due.filter(|&due| due <= now) {
            if self.received.len() == DEPTH {
                // The driver is late. Real bytes would be lost; ours can wait.
                self.come_due = Some(now + self.byte_time());
                break;
            }
            let Some(byte) = self.coming.pop_front() else {
                self.come_due = None;
                break;
            };
            moved.any = true;
            self.received.push_back(byte);
            if self.verbose {
                self.log[1].push(byte);
            }
            self.come_due = (!self.coming.is_empty()).then_some(due + self.byte_time());
            if self.coming.is_empty() && self.log[1].len() > 1 {
                self.report();
            }
        }
        moved
    }

    /// Say what the phone sent and what the card answered, one command to a line.
    fn report(&mut self) {
        let [sent, answered] = std::mem::take(&mut self.log);
        if self.verbose && (!sent.is_empty() || !answered.is_empty()) {
            let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
            eprintln!("  sim: {} -> {}", hex(&sent), hex(&answered));
        }
    }

    /// Level of the `RECEIVED` interrupt.
    pub fn interrupt(&self) -> bool {
        self.received.len() > (self.regs[THRESHOLD as usize / 4] & 31) as usize
    }
}

crate::state::state!(SimIf {
    regs, lines, powered, session, sending, send_due, received, taken, coming, come_due
} skip { sim, commands, verbose, log });

#[cfg(test)]
mod tests {
    use super::*;

    /// Run for a tenth of a second and take what came.
    fn listen(s: &mut SimIf, now: &mut u64) -> Vec<u8> {
        let end = *now + CPU_HZ / 10;
        let mut out = Vec::new();
        while let Some(due) = s.due().filter(|&due| due <= end) {
            s.run(due);
            while s.read(READ_AT) != s.read(WRITE_AT) {
                out.push(s.read(RECEIVE).unwrap() as u8);
            }
        }
        *now = end;
        out
    }

    #[test]
    fn a_card_answers_power_and_commands() {
        let (mut s, mut now) = (SimIf { sim: Some(Sim::new()), ..Default::default() }, 0);
        s.power(true, now);
        assert_eq!(listen(&mut s, &mut now), [0x3b, 0x13, 0x94, b'S', b'I', b'M']);
        for b in [0xa0, 0xf2, 0, 0] {
            s.write(SEND, b, now);
        }
        assert_eq!(s.read(STATUS), Some(0));
        assert!(listen(&mut s, &mut now).is_empty());
        assert_eq!(s.read(STATUS), Some(ALL_SENT));
        s.write(SEND, 2, now);
        assert_eq!(listen(&mut s, &mut now), [0xf2, 0, 0, 0x90, 0]);
        s.power(false, now);
        s.sim = None;
        s.power(true, now);
        assert_eq!(s.due(), None);
    }

    #[test]
    fn the_interrupt_follows_the_threshold() {
        let mut s = SimIf { sim: Some(Sim::new()), ..Default::default() };
        s.write(THRESHOLD, 1, 0);
        s.power(true, 0);
        s.run(START);
        assert!(!s.interrupt());
        s.run(START + s.byte_time());
        assert!(s.interrupt());
        s.read(RECEIVE);
        assert!(!s.interrupt());
        // Emptying leaves the positions equal.
        s.write(FIFO, FIFO_RESET, 0);
        assert_eq!((s.read(READ_AT), s.read(FIFO)), (s.read(WRITE_AT), Some(0)));
    }
}

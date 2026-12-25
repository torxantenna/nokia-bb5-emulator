//! I2C controller at 0x20032200, register-compatible with the one in TI's OMAP parts, used as master
//! only. The camera's image processor is the one device on the bus; other addresses do not answer.

use super::camera::{self, Camera};

const STAT: usize = 0x08 / 4;
const COUNT: usize = 0x18 / 4;
const DATA: usize = 0x1c / 4;
const CON: usize = 0x24 / 4;
const ADDRESS: usize = 0x2c / 4;

const NACK: u32 = 1 << 1;
const READY: u32 = 1 << 2;
const RECEIVED: u32 = 1 << 3;
const SEND: u32 = 1 << 4;
/// The data register holds one byte, not two.
const SINGLE: u32 = 1 << 15;

const CON_START: u32 = 1;
const CON_STOP: u32 = 1 << 1;
const CON_SEND: u32 = 1 << 9;
const CON_ENABLE: u32 = 1 << 15;

#[derive(Default)]
pub struct I2c {
    regs: [u32; 16],
    /// Bytes still to move in the current transfer, and its direction.
    left: u32,
    sending: bool,
    pub camera: Camera,
    /// Addresses the firmware tried in vain, with counts.
    pub probed: std::collections::BTreeMap<u32, u64>,
}

impl I2c {
    pub fn read(&mut self, offset: u32) -> Option<u32> {
        match offset {
            // Revision; the firmware accepts 0x21, 0x22, 0x31, 0x32, 0x36 and 0x38.
            0x00 => Some(0x36),
            // Reset done.
            0x10 => Some(1),
            0x1c => {
                let v = self.regs[DATA];
                if self.regs[STAT] & RECEIVED != 0 {
                    self.left -= self.left.min(2);
                    self.regs[STAT] &= !(RECEIVED | SINGLE);
                    self.go_on();
                }
                Some(v)
            }
            _ => self.regs.get(offset as usize / 4).copied(),
        }
    }

    pub fn write(&mut self, offset: u32, v: u32, now: u64) -> bool {
        let register = offset as usize / 4;
        if register >= self.regs.len() {
            return false;
        }
        match register {
            STAT => {
                // Data that waits raises its bit again.
                self.regs[STAT] &= !(v & !(RECEIVED | SINGLE));
                if self.sending && self.left > 0 {
                    self.regs[STAT] |= SEND;
                }
            }
            DATA if self.sending && self.left > 0 => {
                for byte in v.to_le_bytes().into_iter().take(self.left.min(2) as usize) {
                    self.camera.receive(byte, now);
                }
                self.left -= self.left.min(2);
                self.regs[STAT] &= !SEND;
                self.go_on();
            }
            // Start and stop conditions go out at once, which clears their bits.
            CON => {
                self.regs[CON] = v & !(CON_START | CON_STOP);
                if v & (CON_START | CON_ENABLE) == CON_START | CON_ENABLE {
                    self.start(v & CON_SEND != 0);
                }
            }
            _ => self.regs[register] = v,
        }
        true
    }

    fn start(&mut self, sending: bool) {
        (self.sending, self.left) = (sending, self.regs[COUNT]);
        if self.regs[ADDRESS] != camera::ADDRESS || !self.camera.on() {
            self.left = 0;
            self.regs[STAT] |= NACK | READY;
            *self.probed.entry(self.regs[ADDRESS]).or_default() += 1;
            return;
        }
        self.camera.select(sending);
        self.go_on();
    }

    /// Ask for the next bytes, fetch them, or finish.
    fn go_on(&mut self) {
        self.regs[STAT] |= match self.left {
            0 => READY,
            _ if self.sending => SEND,
            left => {
                let mut bytes = [0; 4];
                bytes.iter_mut().take(left.min(2) as usize).for_each(|b| *b = self.camera.send());
                self.regs[DATA] = u32::from_le_bytes(bytes);
                RECEIVED | if left == 1 { SINGLE } else { 0 }
            }
        };
    }

    pub fn interrupt(&self) -> bool {
        self.regs[1] & self.regs[2] != 0
    }
}

crate::state::state!(I2c { regs, left, sending, camera } skip { probed });

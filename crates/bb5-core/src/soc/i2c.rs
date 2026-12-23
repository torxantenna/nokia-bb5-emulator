//! I2C controller at 0x20032200, register-compatible with the one in TI's OMAP parts.
//! No device is modelled on the bus yet, so every transfer ends without acknowledgement.

const STAT: u32 = 0x08;
const NACK: u32 = 1 << 1;
const READY: u32 = 1 << 2;
const CON_START: u32 = 1;
const CON_STOP: u32 = 1 << 1;
const CON_ENABLE: u32 = 1 << 15;

#[derive(Default)]
pub struct I2c {
    regs: [u32; 16],
    /// Addresses the firmware tried, with counts.
    pub probed: std::collections::BTreeMap<u32, u64>,
}

impl I2c {
    pub fn read(&self, offset: u32) -> Option<u32> {
        match offset {
            // Revision; the firmware accepts 0x21, 0x22, 0x31, 0x32, 0x36 and 0x38.
            0x00 => Some(0x36),
            // Reset done.
            0x10 => Some(1),
            _ => self.regs.get(offset as usize / 4).copied(),
        }
    }

    pub fn write(&mut self, offset: u32, v: u32) -> bool {
        let Some(r) = self.regs.get_mut(offset as usize / 4) else { return false };
        match offset {
            STAT => *r &= !v,
            // Start and stop conditions go out at once, which clears their bits.
            0x24 if v & (CON_START | CON_ENABLE) != CON_START | CON_ENABLE => *r = v & !CON_STOP,
            0x24 => {
                *r = v & !(CON_START | CON_STOP);
                self.regs[STAT as usize / 4] |= NACK | READY;
                *self.probed.entry(self.regs[0x2c / 4]).or_default() += 1;
            }
            _ => *r = v,
        }
        true
    }

    pub fn interrupt(&self) -> bool {
        self.regs[1] & self.regs[2] != 0
    }
}

crate::state::state!(I2c { regs } skip { probed });

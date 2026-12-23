//! MMC/SD controller at 0x20032700, register-compatible with the one in TI's OMAP1 parts.
//! The card slot is empty, so commands that expect a response time out.

const STAT: u32 = 0x10;
const END_OF_COMMAND: u32 = 1;
const COMMAND_TIMEOUT: u32 = 1 << 7;
/// Response type field of the command register; zero means no response.
const RESPONSE: u32 = 7 << 8;

#[derive(Default)]
pub struct Mmc {
    regs: [u32; 0x1c],
    pub commands: u64,
}

impl Mmc {
    pub fn read(&self, offset: u32) -> Option<u32> {
        match offset {
            // Reset done.
            0x68 => Some(1),
            _ => self.regs.get(offset as usize / 4).copied(),
        }
    }

    pub fn write(&mut self, offset: u32, v: u32) -> bool {
        let Some(r) = self.regs.get_mut(offset as usize / 4) else { return false };
        match offset {
            STAT => *r &= !v,
            0x00 => {
                *r = v;
                self.commands += 1;
                self.regs[STAT as usize / 4] |= if v & RESPONSE == 0 { END_OF_COMMAND } else { COMMAND_TIMEOUT };
            }
            _ => *r = v,
        }
        true
    }

    pub fn interrupt(&self) -> bool {
        self.regs[STAT as usize / 4] & self.regs[0x14 / 4] != 0
    }
}

crate::state::state!(Mmc { regs } skip { commands });

//! Receiver of the camera's serial picture data (CCP2) at 0x20020700. DMA takes the data on from
//! here; the interrupt says that a picture has ended.

pub const BASE: u32 = 0x2002_0700;
/// Interrupt source.
pub const SOURCE: usize = 0x73;
/// Where DMA fetches the data.
pub const PORT: u32 = BASE + 0x1c;

const CONTROL: usize = 0x18 / 4;
const CONTROL_ON: u32 = 1;
const STATUS: usize = 0x20 / 4;
/// Interrupts not wanted.
const MASK: usize = 0x24 / 4;

const FRAME_END: u32 = 1 << 3;
/// Clock and data arrive. The firmware takes a picture for broken unless both are set.
const RECEIVING: u32 = 3 << 11;

#[derive(Default)]
pub struct Ccp {
    regs: [u32; 16],
}

impl Ccp {
    /// Reading the status clears its events.
    pub fn read(&mut self, offset: u32) -> Option<u32> {
        let register = offset as usize / 4;
        let v = self.regs.get(register).copied();
        if register == STATUS {
            self.regs[STATUS] &= RECEIVING;
        }
        v
    }

    pub fn write(&mut self, offset: u32, v: u32) -> bool {
        let register = self.regs.get_mut(offset as usize / 4);
        register.map(|r| *r = v).is_some()
    }

    pub fn on(&self) -> bool {
        self.regs[CONTROL] & CONTROL_ON != 0
    }

    pub fn frame_ended(&mut self) {
        self.regs[STATUS] |= FRAME_END | RECEIVING;
    }

    pub fn interrupt(&self) -> bool {
        self.regs[STATUS] & 0x3ff & !self.regs[MASK] != 0
    }
}

crate::state::state!(Ccp { regs });

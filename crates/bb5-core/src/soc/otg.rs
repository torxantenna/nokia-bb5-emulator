//! USB OTG controller at 0x20036700, register-compatible with the one in TI's OMAP1 parts.
//! No cable is ever attached.

const SYSCON1: usize = 1;
const SOFT_RESET: u32 = 1 << 1;
const RESET_DONE: u32 = 1 << 2;

#[derive(Default)]
pub struct Otg {
    regs: [u32; 0x10],
}

impl Otg {
    pub fn read(&self, offset: u32) -> Option<u32> {
        let at = offset as usize / 4;
        let v = self.regs.get(at).copied()?;
        Some(if at == SYSCON1 { v | RESET_DONE } else { v })
    }

    pub fn write(&mut self, offset: u32, v: u32) -> bool {
        let at = offset as usize / 4;
        let Some(r) = self.regs.get_mut(at) else { return false };
        *r = if at == SYSCON1 { v & !SOFT_RESET } else { v };
        true
    }
}

crate::state::state!(Otg { regs });

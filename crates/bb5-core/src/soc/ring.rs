//! Ring DMA controller at 0x20042400: four channels that stream between a 1 KB ring in RAM and a
//! serial peripheral. Registers hold what is written; no data moves yet.

const FLUSH: u32 = 0x18;

pub struct Ring {
    regs: [u32; 0x100],
}

impl Default for Ring {
    fn default() -> Self {
        Ring { regs: [0; 0x100] }
    }
}

impl Ring {
    pub fn read(&self, offset: u32) -> Option<u32> {
        match offset {
            // Cache maintenance finishes at once.
            FLUSH => Some(0),
            _ => self.regs.get(offset as usize / 4).copied(),
        }
    }

    pub fn write(&mut self, offset: u32, v: u32) -> bool {
        self.regs.get_mut(offset as usize / 4).map(|r| *r = v).is_some()
    }
}

crate::state::state!(Ring { regs });

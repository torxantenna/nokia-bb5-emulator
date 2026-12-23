//! GenIO: three groups of 32 pins at 0x20031cb0.
//!
//! Each function (output level, direction, pull) has a value/set/clear register triple per group,
//! 0x10 bytes apart; the pin levels are read from 0x20031d48 + 0x40 * group.

#[derive(Default)]
pub struct Gpio {
    output: [u32; 3],
    /// 1 = input.
    direction: [u32; 3],
    pull: [u32; 3],
    /// Levels driven by the outside world.
    pub inputs: [u32; 3],
}

impl Gpio {
    fn triple(&mut self, offset: u32) -> Option<(&mut u32, u32)> {
        let index = (offset.checked_sub(0xb0)? / 0x10) as usize;
        let bank = match index / 3 {
            0 => &mut self.output,
            1 => &mut self.direction,
            2 => &mut self.pull,
            _ => return None,
        };
        Some((&mut bank[index % 3], offset & 0xf))
    }

    /// `offset` is relative to 0x20031c00.
    pub fn read(&mut self, offset: u32) -> Option<u32> {
        if let 0x148 | 0x188 | 0x1c8 = offset {
            let g = ((offset - 0x148) / 0x40) as usize;
            return Some(self.inputs[g] & self.direction[g] | self.output[g] & !self.direction[g]);
        }
        match self.triple(offset)? {
            (v, 0) => Some(*v),
            _ => None,
        }
    }

    pub fn write(&mut self, offset: u32, v: u32) -> bool {
        match self.triple(offset) {
            Some((r, 0)) => *r = v,
            Some((r, 4)) => *r |= v,
            Some((r, 8)) => *r &= !v,
            _ => return false,
        }
        true
    }

    /// Level the firmware drives on a pin; an undriven pin counts as high.
    pub fn driven(&self, pin: usize) -> bool {
        (self.output[pin / 32] | self.direction[pin / 32]) >> (pin % 32) & 1 != 0
    }

    pub fn set_input(&mut self, pin: usize, high: bool) {
        let g = &mut self.inputs[pin / 32];
        *g = *g & !(1 << (pin % 32)) | (high as u32) << (pin % 32);
    }
}

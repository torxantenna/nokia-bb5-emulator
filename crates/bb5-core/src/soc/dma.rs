//! General DMA channels at 0x20040780 + 0x480 + 0x400 * n; channel n uses interrupt n.

use super::{ccp, mmc};

pub const CHANNELS: usize = 6;

#[derive(Default, Clone, Copy)]
pub struct Channel {
    /// Registers by word offset; the ones used are named below.
    regs: [u32; 16],
    /// Cycle at which the running transfer completes.
    pub done: Option<u64>,
    /// Started, but the card is not ready for it.
    waiting: bool,
}

const START: usize = 0x08 / 4;
const SOURCE: usize = 0x14 / 4;
/// Address increment and unit width in bits, for the source.
const SOURCE_STEP: usize = 0x18 / 4;
const SOURCE_BITS: usize = 0x1c / 4;
const TARGET: usize = 0x20 / 4;
const TARGET_STEP: usize = 0x24 / 4;
const TARGET_BITS: usize = 0x28 / 4;
/// Units to move, less one: units of the device, whose address stays the same.
const LAST: usize = 0x2c / 4;

/// A transfer the bus has to carry out.
pub struct Transfer {
    pub source: u32,
    pub source_step: u32,
    pub source_bytes: u32,
    pub target: u32,
    pub target_step: u32,
    pub target_bytes: u32,
    pub bytes: u32,
}

#[derive(Default)]
pub struct Dma {
    pub channels: [Channel; CHANNELS],
}

/// Split a block offset into channel and register.
fn locate(offset: u32) -> Option<(usize, usize)> {
    let at = offset.checked_sub(0x480)?;
    let (channel, reg) = ((at / 0x400) as usize, (at % 0x400 / 4) as usize);
    (channel < CHANNELS && reg < 16).then_some((channel, reg))
}

impl Dma {
    pub fn read(&self, offset: u32) -> Option<u32> {
        let (c, r) = locate(offset)?;
        Some(self.channels[c].regs[r])
    }

    /// Returns whether the register exists, and the transfer if this write started one.
    pub fn write(&mut self, offset: u32, v: u32) -> (bool, Option<(usize, Transfer)>) {
        let Some((c, r)) = locate(offset) else { return (false, None) };
        let channel = &mut self.channels[c];
        channel.regs[r] = v;
        if r != START {
            return (true, None);
        }
        if v == 0 {
            (channel.done, channel.waiting) = (None, false);
            return (true, None);
        }
        if channel.regs[SOURCE] == mmc::PORT || channel.regs[TARGET] == mmc::PORT || channel.regs[SOURCE] == ccp::PORT {
            channel.waiting = true;
            return (true, None);
        }
        (true, Some((c, channel.transfer())))
    }

    /// Start the transfer that has been waiting for the card.
    pub fn start_card(&mut self, reading: bool) -> Option<(usize, Transfer)> {
        let end = if reading { SOURCE } else { TARGET };
        let c = self.channels.iter().position(|c| c.waiting && c.regs[end] == mmc::PORT)?;
        self.channels[c].waiting = false;
        Some((c, self.channels[c].transfer()))
    }

    /// Whether a transfer waits for a picture from the camera.
    pub fn wants_picture(&self) -> bool {
        self.channels.iter().any(|c| c.waiting && c.regs[SOURCE] == ccp::PORT)
    }

    /// Take `words` words from the camera. Returns where they go, and how many of them. The firmware
    /// asks for one more than a picture has, and tells from the rest whether it was complete; so the
    /// transfer stays open.
    pub fn take_picture(&mut self, words: u32, now: u64) -> Option<(u32, u32)> {
        let c = self.channels.iter_mut().find(|c| c.waiting && c.regs[SOURCE] == ccp::PORT)?;
        let target = c.regs[TARGET];
        let left = c.regs[LAST] + 1;
        let moved = words.min(left);
        c.regs[TARGET] += moved * 4;
        if moved < left {
            c.regs[LAST] = left - moved - 1;
        } else {
            (c.waiting, c.done) = (false, Some(now));
        }
        Some((target, moved))
    }

    /// Finish a due transfer; true if there was one.
    pub fn finish(&mut self, channel: usize, now: u64) -> bool {
        let c = &mut self.channels[channel];
        let due = c.done.is_some_and(|d| now >= d);
        if due {
            c.done = None;
            c.regs[START] = 0;
        }
        due
    }
}

impl Channel {
    fn transfer(&self) -> Transfer {
        let g = &self.regs;
        let target_bytes = (g[TARGET_BITS] / 8).clamp(1, 4);
        let source_bytes = (g[SOURCE_BITS] / 8).clamp(1, 4);
        let unit = if g[SOURCE_STEP] == 0 { source_bytes } else { target_bytes };
        Transfer {
            source: g[SOURCE],
            source_step: g[SOURCE_STEP],
            source_bytes,
            target: g[TARGET],
            target_step: g[TARGET_STEP],
            target_bytes,
            bytes: (g[LAST] + 1) * unit,
        }
    }
}

crate::state::state!(Channel { regs, done, waiting });
crate::state::state!(Dma { channels });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_units_of_the_device() {
        // One block from the card, as the firmware asks for it: 256 halfwords into words.
        let mut dma = Dma::default();
        let mut set = |reg: usize, v| dma.write(0x480 + reg as u32 * 4, v);
        for (reg, v) in [(SOURCE, mmc::PORT), (SOURCE_BITS, 16), (SOURCE_STEP, 0), (TARGET, 0x1000_0000), (TARGET_BITS, 32), (TARGET_STEP, 4), (LAST, 255)] {
            set(reg, v);
        }
        assert!(set(START, 2).1.is_none(), "waits for the card");
        assert!(dma.start_card(false).is_none());
        let (channel, t) = dma.start_card(true).unwrap();
        assert_eq!((channel, t.bytes, t.source_bytes, t.target_bytes), (0, 512, 2, 4));
        assert!(dma.start_card(true).is_none());
    }
}

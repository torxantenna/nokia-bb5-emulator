//! General DMA channels at 0x20040780 + 0x480 + 0x400 * n; channel n uses interrupt n.

pub const CHANNELS: usize = 6;

#[derive(Default, Clone, Copy)]
pub struct Channel {
    /// Registers by word offset; the ones used are named below.
    regs: [u32; 16],
    /// Cycle at which the running transfer completes.
    pub done: Option<u64>,
}

const START: usize = 0x08 / 4;
const SOURCE: usize = 0x14 / 4;
/// Address increment and unit width in bits, for the source.
const SOURCE_STEP: usize = 0x18 / 4;
const SOURCE_BITS: usize = 0x1c / 4;
const TARGET: usize = 0x20 / 4;
const TARGET_STEP: usize = 0x24 / 4;
const TARGET_BITS: usize = 0x28 / 4;
/// Target units to move, less one.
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
            channel.done = None;
            return (true, None);
        }
        let g = &channel.regs;
        let target_bytes = (g[TARGET_BITS] / 8).clamp(1, 4);
        let t = Transfer {
            source: g[SOURCE],
            source_step: g[SOURCE_STEP],
            source_bytes: (g[SOURCE_BITS] / 8).clamp(1, 4),
            target: g[TARGET],
            target_step: g[TARGET_STEP],
            target_bytes,
            bytes: (g[LAST] + 1) * target_bytes,
        };
        (true, Some((c, t)))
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

crate::state::state!(Channel { regs, done });
crate::state::state!(Dma { channels });

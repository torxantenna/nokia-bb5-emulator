//! GenIO: three groups of 32 pins at 0x20031cb0.
//!
//! Each function (output level, direction, pull) has a value/set/clear register triple per group,
//! 0x10 bytes apart. Each group also has an input and interrupt block at 0x20031d40 + 0x40 * group.
//!
//! Group 2 is special above bit 9: those lines are hard-wired to the power-management chips. Bits
//! 15-20 of its output register drive the serial lines by hand for the firmware's self-tests, and
//! bits 16-18 of its level register read the return lines. The two sets are numbered separately.

/// First pin that is a dedicated input whatever its direction bit says.
const FIRST_DEDICATED: usize = 74;
/// Interrupt lines from the two power-management chips.
pub const AVILMA_IRQ: usize = 74;
pub const BETTY_IRQ: usize = 75;

/// Keypad matrix, from the firmware's tables (03.43 0xf0d84708). The firmware pulls one column low
/// at a time and reads the rows; a key's number is row * 5 + column.
const COLUMNS: [usize; 5] = [36, 37, 38, 39, 40];
const ROWS: [usize; 5] = [32, 33, 34, 35, 41];
/// A key with its own line, low while pressed.
pub const SINGLE_KEY: usize = 42;
/// Fold sensor: high while the phone is open.
pub const FOLD: usize = 50;

/// Interrupt sources by pin, from the firmware's own table (03.43 0xf0d5add8). It stops at pin 73;
/// 74, 75 and 83 come from the drivers that use them.
const fn source(pin: usize) -> Option<usize> {
    Some(match pin {
        23 => 0xc6,
        31 => 0xc7,
        46 => 0xcc,
        47 => 0xcd,
        50 => 0xcb,
        62 => 0xce,
        69 => 0xcf,
        72 | 73 => 0xc9,
        74 => 0xd8,
        75 => 0xd9,
        83 => 0xd1,
        0..=15 => 0xd2,
        16..=22 => 0xd3,
        24..=30 => 0xd4,
        32..=45 => 0xc8,
        48..=55 => 0xd5,
        56..=63 => 0xd6,
        64..=71 => 0xd7,
        _ => return None,
    })
}
/// Range of interrupt sources that belong to GenIO.
pub const SOURCES: std::ops::RangeInclusive<usize> = 0xc6..=0xd9;

/// Serial lines in group 2's output register, as bit numbers.
pub mod out {
    pub const EAR_DATA_A: u32 = 15;
    pub const EAR_DATA_B: u32 = 16;
    pub const SIM_CLOCK: u32 = 17;
    pub const SIM_IO_CONTROL: u32 = 18;
    pub const SLEEP_X: u32 = 20;
}
/// Return lines in group 2's level register, as pin numbers.
pub mod back {
    pub const MIC_DATA: usize = 64 + 16;
    pub const SIM_DATA: usize = 64 + 17;
    pub const SLEEP_CLOCK: usize = 64 + 18;
}

#[derive(Default)]
struct Interrupts {
    enabled: u32,
    /// Edges seen and not yet cleared.
    latched: u32,
    /// Follow the level instead of latching an edge.
    level: u32,
    /// Active low, or falling edge.
    low: u32,
    /// Pin levels at the last update.
    seen: u32,
}

impl Interrupts {
    fn status(&self) -> u32 {
        self.latched | (self.seen ^ self.low) & self.level
    }
}

pub struct Gpio {
    output: [u32; 3],
    /// 1 = input.
    direction: [u32; 3],
    pull: [u32; 3],
    /// Levels driven by the outside world.
    inputs: [u32; 3],
    interrupts: [Interrupts; 3],
    /// Matrix keys held down.
    keys: [bool; 25],
}

impl Default for Gpio {
    fn default() -> Self {
        let mut g = Gpio {
            output: [0; 3],
            direction: [0; 3],
            pull: [0; 3],
            inputs: [0; 3],
            interrupts: Default::default(),
            keys: [false; 25],
        };
        g.set_input(SINGLE_KEY, true);
        g.set_input(FOLD, true);
        g
    }
}

impl Gpio {
    /// Level the outside world drives on a pin.
    pub fn input(&self, pin: usize) -> bool {
        self.inputs[pin / 32] >> (pin % 32) & 1 != 0
    }

    /// Take over keys and external levels from before a reset.
    pub fn set_inputs_of(&mut self, old: &Gpio) {
        (self.inputs, self.keys) = (old.inputs, old.keys);
    }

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

    fn level(&self, group: usize) -> u32 {
        let mut input = self.direction[group];
        if group == FIRST_DEDICATED / 32 {
            input |= !0 << (FIRST_DEDICATED % 32);
        }
        self.inputs[group] & input | self.output[group] & !input
    }

    /// Latch the edges since the last call.
    fn update(&mut self) {
        for (r, &row) in ROWS.iter().enumerate() {
            let low = COLUMNS.iter().enumerate().any(|(c, &column)| self.keys[r * 5 + c] && !self.driven(column));
            let g = &mut self.inputs[row / 32];
            *g = *g & !(1 << (row % 32)) | (!low as u32) << (row % 32);
        }
        for group in 0..3 {
            let now = self.level(group);
            let i = &mut self.interrupts[group];
            let changed = now ^ i.seen;
            i.latched |= changed & (now ^ i.low) & !i.level;
            i.seen = now;
        }
    }

    /// Whether the interrupt source has an enabled pin asking for service.
    pub fn requesting(&self, wanted: usize) -> bool {
        self.interrupts.iter().enumerate().any(|(group, i)| {
            let active = i.enabled & i.status();
            active != 0 && (0..32).any(|bit| active >> bit & 1 != 0 && source(group * 32 + bit) == Some(wanted))
        })
    }

    /// `offset` is relative to 0x20031c00.
    pub fn read(&mut self, offset: u32) -> Option<u32> {
        if let 0x140..=0x1ff = offset {
            let i = &self.interrupts[(offset as usize - 0x140) / 0x40];
            return match offset & 0x3f {
                0x08 => Some(i.seen),
                0x0c => Some(i.enabled),
                0x20 => Some(i.status()),
                // Lowest pin asking for service, or all ones.
                0x3c => Some(match i.enabled & i.status() {
                    0 => u32::MAX,
                    active => active.trailing_zeros(),
                }),
                _ => None,
            };
        }
        match self.triple(offset)? {
            (v, 0) => Some(*v),
            // The self-tests read back the set register; it has no state of its own.
            (_, 4) => Some(0),
            _ => None,
        }
    }

    pub fn write(&mut self, offset: u32, v: u32) -> bool {
        if let 0x140..=0x1ff = offset {
            let i = &mut self.interrupts[(offset as usize - 0x140) / 0x40];
            match offset & 0x3f {
                // Block clock; always on here.
                0x04 => {}
                0x0c => i.enabled = v,
                0x10 => i.enabled |= v,
                0x14 => i.enabled &= !v,
                0x20 => i.latched &= !v,
                0x28 => i.level &= !v,
                0x2c => i.level |= v,
                0x34 => i.low &= !v,
                0x38 => i.low |= v,
                _ => return false,
            }
            return true;
        }
        match self.triple(offset) {
            Some((r, 0)) => *r = v,
            Some((r, 4)) => *r |= v,
            Some((r, 8)) => *r &= !v,
            _ => return false,
        }
        self.update();
        true
    }

    /// State of one of the group 2 serial lines in `out`.
    pub fn serial_line(&self, bit: u32) -> bool {
        self.output[2] >> bit & 1 != 0
    }

    /// Level the firmware drives on a pin; an undriven pin counts as high.
    pub fn driven(&self, pin: usize) -> bool {
        (self.output[pin / 32] | self.direction[pin / 32]) >> (pin % 32) & 1 != 0
    }

    /// Press or release a matrix key.
    pub fn set_key(&mut self, key: usize, down: bool) {
        self.keys[key] = down;
        self.update();
    }

    pub fn set_input(&mut self, pin: usize, high: bool) {
        let g = &mut self.inputs[pin / 32];
        *g = *g & !(1 << (pin % 32)) | (high as u32) << (pin % 32);
        self.update();
    }
}

crate::state::state!(Interrupts { enabled, latched, level, low, seen });
crate::state::state!(Gpio { output, direction, pull, inputs, interrupts, keys });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_interrupt_follows_the_pin() {
        let mut g = Gpio::default();
        for r in [0x1f4, 0x1ec, 0x1e0, 0x1d0] {
            assert!(g.write(r, 1 << 11));
        }
        assert!(!g.requesting(0xd9));
        g.set_input(BETTY_IRQ, true);
        assert!(g.requesting(0xd9));
        assert_eq!(g.read(0x1fc), Some(11));
        // Clearing the status does not help while the line is still high.
        g.write(0x1e0, 1 << 11);
        assert!(g.requesting(0xd9));
        g.set_input(BETTY_IRQ, false);
        assert!(!g.requesting(0xd9));
    }

    #[test]
    fn keypad_shows_a_key_only_in_its_column() {
        let mut g = Gpio::default();
        // Rows and columns as inputs, then column 1 (pin 37) driven low.
        g.write(0xf4, 0x3ff);
        g.set_key(2 * 5 + 1, true);
        assert_eq!(g.read(0x188).unwrap() & 0xf, 0xf);
        g.write(0xf8, 1 << 5);
        assert_eq!(g.read(0x188).unwrap() & 0xf, 0b1011);
        g.set_key(2 * 5 + 1, false);
        assert_eq!(g.read(0x188).unwrap() & 0xf, 0xf);
    }

    #[test]
    fn falling_edge_is_latched_until_cleared() {
        let mut g = Gpio::default();
        g.write(0xe4, 1 << 5);
        g.set_input(5, true);
        for r in [0x168, 0x178, 0x160, 0x150] {
            g.write(r, 1 << 5);
        }
        assert!(!g.requesting(0xd2));
        g.set_input(5, false);
        g.set_input(5, true);
        assert!(g.requesting(0xd2));
        g.write(0x160, 1 << 5);
        assert!(!g.requesting(0xd2));
    }
}

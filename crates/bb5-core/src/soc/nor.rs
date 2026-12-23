//! Samsung 64 MB x16 NOR (manufacturer 0xEC, device 0x220C) with the AMD-style command set.

const MANUFACTURER: u16 = 0x00ec;
const DEVICE: u16 = 0x220c;
const BLOCK: usize = 0x2_0000;
/// Virtual cycles a block erase takes (2 ms; the real chip needs a few hundred). The firmware's
/// driver insists on seeing the chip busy after it starts one.
const ERASE_CYCLES: u64 = super::timer::CPU_HZ / 500;
/// Status while erasing: DQ7 low, DQ6 and DQ2 toggling, DQ3 set.
const BUSY: u16 = 0x08;
const TOGGLE: u16 = 0x44;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Array,
    Unlock1,
    Unlock2,
    Identify,
    Cfi,
    Program,
    EraseSetup,
    EraseUnlock1,
    EraseUnlock2,
    BufferCount { sector: usize },
    BufferData { left: u32 },
    BufferConfirm,
}

/// A block erase in progress. The block already reads as erased underneath.
struct Erase {
    block: usize,
    until: u64,
    /// Cycles left, while suspended.
    suspended: Option<u64>,
    toggle: u16,
}

pub struct Nor {
    pub bytes: Vec<u8>,
    erasing: Option<Erase>,
    state: State,
    /// Blocks changed since the image was loaded, for the save overlay.
    pub dirty: std::collections::BTreeSet<u32>,
    /// Commands no state understood: (address, value, state).
    pub unknown: Vec<(u32, u16, String)>,
}

impl Nor {
    pub fn new(bytes: Vec<u8>) -> Self {
        Nor { bytes, erasing: None, state: State::Array, dirty: Default::default(), unknown: Vec::new() }
    }

    /// Whether plain reads return the array everywhere.
    #[inline]
    pub fn is_array(&self) -> bool {
        self.erasing.is_none() && !matches!(self.state, State::Identify | State::Cfi)
    }

    /// Read while in a special state.
    pub fn read(&mut self, at: u32, now: u64) -> u32 {
        if self.erasing.as_ref().is_some_and(|e| e.suspended.is_none() && now >= e.until) {
            self.erasing = None;
        }
        if let Some(e) = &mut self.erasing {
            e.toggle ^= TOGGLE;
        }
        let word = at & !3;
        let v = self.half(word) as u32 | (self.half(word + 2) as u32) << 16;
        v >> ((at & 3) * 8)
    }

    fn half(&self, at: u32) -> u16 {
        match self.state {
            State::Identify => match at >> 1 & 0xff {
                0 => MANUFACTURER,
                1 => DEVICE,
                _ => 0,
            },
            State::Cfi => 0,
            _ => match &self.erasing {
                Some(e) if e.suspended.is_none() && at as usize / BLOCK == e.block => {
                    BUSY | e.toggle
                }
                _ => {
                    let at = at as usize;
                    self.bytes.get(at..at + 2).map_or(0xffff, |b| u16::from_le_bytes([b[0], b[1]]))
                }
            },
        }
    }

    fn program(&mut self, at: usize, v: u16) {
        for (i, b) in v.to_le_bytes().into_iter().enumerate() {
            if let Some(cell) = self.bytes.get_mut(at + i) {
                // Programming can only clear bits.
                *cell &= b;
            }
        }
        self.dirty.insert((at / BLOCK) as u32);
    }

    fn erase(&mut self, at: usize, now: u64) {
        self.erasing = Some(Erase { block: at / BLOCK, until: now + ERASE_CYCLES, suspended: None, toggle: 0 });
        let start = at & !(BLOCK - 1);
        if let Some(b) = self.bytes.get_mut(start..start + BLOCK) {
            b.fill(0xff);
        }
        self.dirty.insert((start / BLOCK) as u32);
    }

    pub fn write(&mut self, at: u32, v: u32, size: u32, now: u64) {
        if size == 4 {
            self.command(at, v as u16, now);
            self.command(at + 2, (v >> 16) as u16, now);
        } else {
            self.command(at, v as u16, now);
        }
    }

    fn command(&mut self, at: u32, v: u16, now: u64) {
        use State::*;
        let cell = at >> 1 & 0xfff;
        let low = v & 0xff;
        self.state = match (self.state, low) {
            (Program, _) => {
                self.program(at as usize, v);
                Array
            }
            (BufferCount { .. }, _) => BufferData { left: v as u32 + 1 },
            (BufferData { left }, _) => {
                self.program(at as usize, v);
                if left > 1 {
                    BufferData { left: left - 1 }
                } else {
                    BufferConfirm
                }
            }
            (BufferConfirm, 0x29) => Array,
            (EraseUnlock2, 0x30) => {
                self.erase(at as usize, now);
                Array
            }
            (_, 0xf0) => Array,
            // Erase suspend and resume.
            (Array, 0xb0) => {
                if let Some(e) = &mut self.erasing {
                    e.suspended.get_or_insert(e.until.saturating_sub(now));
                }
                Array
            }
            (Array, 0x30) => {
                if let Some(e) = &mut self.erasing {
                    if let Some(left) = e.suspended.take() {
                        e.until = now + left;
                    }
                }
                Array
            }
            (EraseSetup, 0xaa) if cell & 0x7ff == 0x555 => EraseUnlock1,
            (EraseUnlock1, 0x55) if cell & 0x7ff == 0x2aa => EraseUnlock2,
            (Array | Identify | Cfi, 0xaa) if cell & 0x7ff == 0x555 => Unlock1,
            (Array | Identify, 0x98) => Cfi,
            (Unlock1, 0x55) if cell & 0x7ff == 0x2aa => Unlock2,
            (Unlock2, 0x90) => Identify,
            (Unlock2, 0xa0) => Program,
            (Unlock2, 0x80) => EraseSetup,
            (Unlock2, 0x25) => BufferCount { sector: at as usize },
            // Block lock and unlock; protection is not modelled.
            (Array, 0x60) => Array,
            // The burst configuration is carried by the address; reads behave the same.
            (Unlock2, 0xc0) => Array,
            (state, _) => {
                if self.unknown.len() < 64 {
                    self.unknown.push((at, v, format!("{state:?}")));
                }
                Array
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erase_reports_busy_can_be_suspended_and_finishes() {
        let mut nor = Nor::new(vec![0; 4 * BLOCK]);
        let at = 2 * BLOCK as u32;
        for (a, v) in [(0xaaa, 0xaa), (0x554, 0x55), (0xaaa, 0x80), (0xaaa, 0xaa), (0x554, 0x55), (at, 0x30)] {
            nor.write(a, v, 2, 0);
        }
        let (first, second) = (nor.read(at, 1), nor.read(at, 1));
        assert_eq!(first & 0x80, 0);
        assert_ne!(first & 0x40, second & 0x40);
        assert_eq!(nor.read(0, 1), 0, "other blocks stay readable");
        nor.write(at, 0xb0, 2, ERASE_CYCLES / 2);
        assert_eq!(nor.read(at, 9 * ERASE_CYCLES), u32::MAX);
        nor.write(at, 0x30, 2, 10 * ERASE_CYCLES);
        assert!(!nor.is_array());
        assert_eq!(nor.read(at, 11 * ERASE_CYCLES), u32::MAX);
        assert!(nor.is_array());
    }
}

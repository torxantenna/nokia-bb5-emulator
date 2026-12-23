//! Samsung 64 MB x16 NOR (manufacturer 0xEC, device 0x220C) with the AMD-style command set.

use crate::state::{hash, read, Error, State, HASH_START};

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
enum Mode {
    Array,
    Unlock1,
    Unlock2,
    Identify,
    Cfi,
    Program,
    EraseSetup,
    EraseUnlock1,
    EraseUnlock2,
    BufferCount,
    BufferData { left: u32 },
    BufferConfirm,
}

/// A block erase in progress. The block already reads as erased underneath.
#[derive(Default)]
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
    mode: Mode,
    /// Blocks changed since the image was loaded, for the save overlay.
    pub dirty: std::collections::BTreeSet<u32>,
    /// Commands no state understood: (address, value, state).
    pub unknown: Vec<(u32, u16, String)>,
}

impl Nor {
    pub fn new(bytes: Vec<u8>) -> Self {
        Nor { bytes, erasing: None, mode: Mode::Array, dirty: Default::default(), unknown: Vec::new() }
    }

    /// Forget commands in progress.
    pub fn reset(&mut self) {
        (self.erasing, self.mode) = (None, Mode::Array);
    }

    /// Whether plain reads return the array everywhere.
    #[inline]
    pub fn is_array(&self) -> bool {
        self.erasing.is_none() && !matches!(self.mode, Mode::Identify | Mode::Cfi)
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

    /// Hash of the whole chip except these blocks.
    fn fingerprint(&self, except: &std::collections::BTreeSet<u32>) -> u64 {
        let blocks = self.bytes.chunks(BLOCK).enumerate().filter(|(i, _)| !except.contains(&(*i as u32)));
        blocks.fold(hash(HASH_START, &(self.bytes.len() as u64).to_le_bytes()), |h, (_, b)| hash(h, b))
    }

    fn half(&self, at: u32) -> u16 {
        match self.mode {
            Mode::Identify => match at >> 1 & 0xff {
                0 => MANUFACTURER,
                1 => DEVICE,
                _ => 0,
            },
            Mode::Cfi => 0,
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
        use Mode::*;
        let cell = at >> 1 & 0xfff;
        let low = v & 0xff;
        self.mode = match (self.mode, low) {
            (Program, _) => {
                self.program(at as usize, v);
                Array
            }
            (BufferCount, _) => BufferData { left: v as u32 + 1 },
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
            (Unlock2, 0x25) => BufferCount,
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

impl State for Mode {
    fn save(&self, out: &mut Vec<u8>) {
        use Mode::*;
        let (kind, detail) = match *self {
            Array => (0, 0),
            Unlock1 => (1, 0),
            Unlock2 => (2, 0),
            Identify => (3, 0),
            Cfi => (4, 0),
            Program => (5, 0),
            EraseSetup => (6, 0),
            EraseUnlock1 => (7, 0),
            EraseUnlock2 => (8, 0),
            BufferCount => (9, 0),
            BufferData { left } => (10, left),
            BufferConfirm => (11, 0),
        };
        (kind, detail).save(out);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        use Mode::*;
        let (kind, left) = read::<(u32, u32)>(from)?;
        let plain = [Array, Unlock1, Unlock2, Identify, Cfi, Program, EraseSetup, EraseUnlock1, EraseUnlock2, BufferCount];
        *self = match kind {
            10 => BufferData { left },
            11 => BufferConfirm,
            _ => *plain.get(kind as usize).ok_or(Error::Damaged)?,
        };
        Ok(())
    }
}
crate::state::state!(Erase { block, until, suspended, toggle });

/// Only the blocks that differ from the firmware are saved, with a hash of the others.
impl State for Nor {
    fn save(&self, out: &mut Vec<u8>) {
        self.fingerprint(&self.dirty).save(out);
        self.dirty.len().save(out);
        for &block in &self.dirty {
            block.save(out);
            out.extend(&self.bytes[block as usize * BLOCK..][..BLOCK]);
        }
        self.erasing.save(out);
        self.mode.save(out);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        let fingerprint: u64 = read(from)?;
        let mut blocks = std::collections::BTreeMap::new();
        for _ in 0..read::<usize>(from)? {
            let block: u32 = read(from)?;
            if (block as usize + 1) * BLOCK > self.bytes.len() || from.len() < BLOCK {
                return Err(Error::Damaged);
            }
            let (bytes, rest) = from.split_at(BLOCK);
            blocks.insert(block, bytes);
            *from = rest;
        }
        let dirty = blocks.keys().copied().collect();
        if self.fingerprint(&dirty) != fingerprint {
            return Err(Error::Firmware);
        }
        for (block, bytes) in blocks {
            self.bytes[block as usize * BLOCK..][..BLOCK].copy_from_slice(bytes);
        }
        self.dirty = dirty;
        self.erasing.load(from)?;
        self.mode.load(from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_changes_and_refuses_other_firmware() {
        let mut nor = Nor::new(vec![0xf0; 4 * BLOCK]);
        nor.program(BLOCK + 2, 0x1234);
        let mut saved = Vec::new();
        nor.save(&mut saved);
        assert!(saved.len() < 2 * BLOCK);
        let mut fresh = Nor::new(vec![0xf0; 4 * BLOCK]);
        fresh.load(&mut &saved[..]).unwrap();
        assert!(fresh.bytes == nor.bytes && fresh.dirty == nor.dirty);
        let mut other = Nor::new(vec![0xf1; 4 * BLOCK]);
        assert_eq!(other.load(&mut &saved[..]), Err(Error::Firmware));
    }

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

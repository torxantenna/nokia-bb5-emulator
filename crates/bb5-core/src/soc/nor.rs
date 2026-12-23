//! Samsung 64 MB x16 NOR (manufacturer 0xEC, device 0x220C) with the AMD-style command set.

const MANUFACTURER: u16 = 0x00ec;
const DEVICE: u16 = 0x220c;
const BLOCK: usize = 0x2_0000;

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

pub struct Nor {
    pub bytes: Vec<u8>,
    state: State,
    /// Blocks changed since the image was loaded, for the save overlay.
    pub dirty: std::collections::BTreeSet<u32>,
    /// Commands no state understood: (address, value, state).
    pub unknown: Vec<(u32, u16, String)>,
}

impl Nor {
    pub fn new(bytes: Vec<u8>) -> Self {
        Nor { bytes, state: State::Array, dirty: Default::default(), unknown: Vec::new() }
    }

    #[inline]
    pub fn is_array(&self) -> bool {
        !matches!(self.state, State::Identify | State::Cfi)
    }

    pub fn read(&self, at: u32) -> u32 {
        let half = |at: u32| match self.state {
            State::Identify => match at >> 1 & 0xff {
                0 => MANUFACTURER,
                1 => DEVICE,
                _ => 0,
            },
            _ => 0,
        };
        half(at) as u32 | (half(at + 2) as u32) << 16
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

    fn erase(&mut self, at: usize) {
        let start = at & !(BLOCK - 1);
        if let Some(b) = self.bytes.get_mut(start..start + BLOCK) {
            b.fill(0xff);
        }
        self.dirty.insert((start / BLOCK) as u32);
    }

    pub fn write(&mut self, at: u32, v: u32, size: u32) {
        if size == 4 {
            self.command(at, v as u16);
            self.command(at + 2, (v >> 16) as u16);
        } else {
            self.command(at, v as u16);
        }
    }

    fn command(&mut self, at: u32, v: u16) {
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
                self.erase(at as usize);
                Array
            }
            (_, 0xf0) => Array,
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

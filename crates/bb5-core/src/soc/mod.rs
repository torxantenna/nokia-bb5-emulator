//! RAP3G system-on-chip: physical memory map and devices.
//!
//! No public register documentation exists. Everything here was recovered from the firmware; see
//! docs/memory-map.md for the evidence behind each block.

pub mod cbus;
pub mod nor;
pub mod xti;

use crate::cpu::Bus;
use std::collections::BTreeMap;

pub const SDRAM_BASE: u32 = 0x1000_0000;
pub const SDRAM_SIZE: usize = 32 << 20;
pub const IRAM_BASE: u32 = 0x0800_0000;
pub const IRAM_SIZE: usize = 64 << 10;

/// How often and from where an unmodelled register was touched.
#[derive(Clone, Debug, Default)]
pub struct Touch {
    pub reads: u64,
    pub writes: u64,
    pub first_pc: u32,
    pub last_pc: u32,
    pub last_write: u32,
}

pub struct Soc {
    pub nor: nor::Nor,
    pub sdram: Vec<u8>,
    pub iram: Vec<u8>,
    pub trace: xti::Xti,
    pub cbus: cbus::Cbus,
    /// RAM contents while the controller is in the wrong mode for the fitted chip.
    parked_sdram: Vec<u8>,
    /// Last value written to registers without specific behaviour.
    registers: BTreeMap<u32, u32>,
    /// Accesses nothing models, by word address.
    pub unmodelled: BTreeMap<u32, Touch>,
    /// Address of the running instruction, for diagnostics.
    pub pc: u32,
    /// Virtual time in CPU cycles.
    pub cycles: u64,
    /// Log each device access when set.
    pub verbose: bool,
}

fn get<const N: usize>(mem: &[u8], at: usize) -> [u8; N] {
    match mem.get(at..at + N) {
        Some(b) => b.try_into().unwrap(),
        None => [0; N],
    }
}
fn put<const N: usize>(mem: &mut [u8], at: usize, v: [u8; N]) {
    if let Some(b) = mem.get_mut(at..at + N) {
        b.copy_from_slice(&v);
    }
}

enum Region {
    Nor(u32),
    Sdram(usize),
    Iram(usize),
    Device,
}

#[inline]
fn region(pa: u32) -> Region {
    match pa >> 26 {
        0 | 1 => Region::Nor(pa),
        2 => Region::Iram((pa - IRAM_BASE) as usize),
        4 => Region::Sdram((pa - SDRAM_BASE) as usize % SDRAM_SIZE),
        _ => Region::Device,
    }
}

impl Soc {
    pub fn new(flash: Vec<u8>) -> Self {
        Soc {
            nor: nor::Nor::new(flash),
            sdram: vec![0; SDRAM_SIZE],
            iram: vec![0; IRAM_SIZE],
            trace: Default::default(),
            cbus: Default::default(),
            parked_sdram: Vec::new(),
            registers: BTreeMap::new(),
            unmodelled: BTreeMap::new(),
            pc: 0,
            cycles: 0,
            verbose: false,
        }
    }

    fn touch(&mut self, pa: u32) -> &mut Touch {
        let pc = self.pc;
        let t = self.unmodelled.entry(pa & !3).or_insert(Touch { first_pc: pc, ..Default::default() });
        t.last_pc = pc;
        t
    }

    fn stored(&self, pa: u32) -> u32 {
        self.registers.get(&(pa & !3)).copied().unwrap_or(0)
    }

    #[cold]
    fn device_read(&mut self, pa: u32, size: u32) -> u32 {
        let v = match pa {
            0x2003_0700..=0x2003_07ff => self.cbus.read(pa & 0xff),
            // Chip identity. The 3G variant has type 0; the version is a guess (docs/MISSING.md).
            0x2003_0300 => 0x0000_2000,
            // PLL control: bit 0 reports lock.
            0x2003_2d20 | 0x2003_2d40 | 0x2003_2d80 => self.stored(pa) | 1,
            _ => {
                self.touch(pa).reads += 1;
                self.stored(pa) >> ((pa & 3) * 8)
            }
        };
        if self.verbose {
            eprintln!("  {:08x}: read{} {pa:08x} -> {v:x}", self.pc, size * 8);
        }
        v
    }

    #[cold]
    fn device_write(&mut self, pa: u32, v: u32, size: u32) {
        if self.verbose && !(0x2010_0000..0x2020_0000).contains(&pa) {
            eprintln!("  {:08x}: write{} {pa:08x} <- {v:x}", self.pc, size * 8);
        }
        if pa == 0x1400_0028 {
            // The fitted chip is DDR (mode 0x101); it does not answer in SDR mode (0x11).
            if (v == 0x11) == self.parked_sdram.is_empty() {
                std::mem::swap(&mut self.sdram, &mut self.parked_sdram);
            }
        }
        match pa {
            0x2010_0000..=0x201f_ffff => self.trace.write(pa & 0xf_ffff, v, size),
            0x2003_0700..=0x2003_07ff => self.cbus.write(pa & 0xff, v),
            0x2003_2d20 | 0x2003_2d40 | 0x2003_2d80 => {
                self.registers.insert(pa, v);
            }
            _ => {
                let shift = (pa & 3) * 8;
                let mask = if size == 4 { u32::MAX } else { ((1 << (size * 8)) - 1) << shift };
                let merged = self.stored(pa) & !mask | v << shift & mask;
                self.registers.insert(pa & !3, merged);
                let t = self.touch(pa);
                t.writes += 1;
                t.last_write = v;
            }
        }
    }
}

macro_rules! access {
    ($read:ident, $write:ident, $t:ty, $size:expr) => {
        #[inline]
        fn $read(&mut self, pa: u32) -> $t {
            match region(pa) {
                Region::Sdram(at) => <$t>::from_le_bytes(get(&self.sdram, at)),
                Region::Nor(at) if self.nor.is_array() => <$t>::from_le_bytes(get(&self.nor.bytes, at as usize)),
                Region::Nor(at) => self.nor.read(at) as $t,
                Region::Iram(at) => <$t>::from_le_bytes(get(&self.iram, at)),
                Region::Device => self.device_read(pa, $size) as $t,
            }
        }
        #[inline]
        fn $write(&mut self, pa: u32, v: $t) {
            match region(pa) {
                Region::Sdram(at) => put(&mut self.sdram, at, v.to_le_bytes()),
                Region::Iram(at) => put(&mut self.iram, at, v.to_le_bytes()),
                Region::Nor(at) => self.nor.write(at, v as u32, $size),
                Region::Device => self.device_write(pa, v as u32, $size),
            }
        }
    };
}

impl Bus for Soc {
    access!(read8, write8, u8, 1);
    access!(read16, write16, u16, 2);
    access!(read32, write32, u32, 4);

    #[inline]
    fn fetch32(&mut self, pa: u32) -> u32 {
        match region(pa) {
            Region::Nor(at) => u32::from_le_bytes(get(&self.nor.bytes, at as usize)),
            Region::Sdram(at) => u32::from_le_bytes(get(&self.sdram, at)),
            Region::Iram(at) => u32::from_le_bytes(get(&self.iram, at)),
            Region::Device => 0,
        }
    }
}

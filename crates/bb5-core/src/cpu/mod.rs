//! ARM926EJ-S interpreter: ARMv5TE ARM and Thumb, CP15, MMU, base-restored aborts.

mod arm;
mod mmu;
mod thumb;

pub use mmu::Mmu;

/// Physical memory and device access. Addresses are aligned to the access size.
pub trait Bus {
    fn read8(&mut self, pa: u32) -> u8;
    fn read16(&mut self, pa: u32) -> u16;
    fn read32(&mut self, pa: u32) -> u32;
    fn write8(&mut self, pa: u32, v: u8);
    fn write16(&mut self, pa: u32, v: u16);
    fn write32(&mut self, pa: u32, v: u32);
    /// Instruction fetch; must not have side effects.
    fn fetch32(&mut self, pa: u32) -> u32 {
        self.read32(pa)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exception {
    Undefined,
    Swi,
    Bkpt,
    /// Fault status and address, already in FSR/FAR layout.
    DataAbort { status: u32, address: u32 },
    PrefetchAbort { status: u32, address: u32 },
}
/// An exception was raised; it is in `Cpu::raised`.
#[derive(Clone, Copy)]
struct Raised;
type Exec = Result<(), Raised>;
type Mem<T> = Result<T, Raised>;

pub const USR: u32 = 0x10;
pub const FIQ: u32 = 0x11;
pub const IRQ: u32 = 0x12;
pub const SVC: u32 = 0x13;
pub const ABT: u32 = 0x17;
pub const UND: u32 = 0x1b;
pub const SYS: u32 = 0x1f;

const T: u32 = 1 << 5;
const F: u32 = 1 << 6;
const I: u32 = 1 << 7;

fn bank(mode: u32) -> usize {
    match mode {
        FIQ => 1,
        IRQ => 2,
        SVC => 3,
        ABT => 4,
        UND => 5,
        _ => 0,
    }
}

#[derive(Clone)]
pub struct Cpu {
    /// While an instruction runs, r[15] is its address + 8 (ARM) or + 4 (Thumb).
    pub r: [u32; 16],
    /// Address of the next instruction.
    pub pc: u32,
    /// Address of the instruction being executed.
    pub at: u32,
    n: bool,
    z: bool,
    c: bool,
    v: bool,
    q: bool,
    pub thumb: bool,
    /// Mode, I and F bits.
    control: u32,
    banked: [[u32; 2]; 6],
    low_banked: [[u32; 5]; 2],
    spsr: [u32; 6],
    pub mmu: Mmu,
    /// Set by wait-for-interrupt.
    pub halted: bool,
    pub instructions: u64,
    /// The mode, the interrupt masks or the system registers may have changed: look for interrupts.
    pub changed: bool,
    raised: Exception,
    pub last_exception: Option<(Exception, u32)>,
}

impl Default for Cpu {
    fn default() -> Self {
        Cpu {
            r: [0; 16],
            pc: 0,
            at: 0,
            n: false,
            z: false,
            c: false,
            v: false,
            q: false,
            thumb: false,
            control: SVC | I | F,
            banked: [[0; 2]; 6],
            low_banked: [[0; 5]; 2],
            spsr: [0; 6],
            mmu: Mmu::default(),
            halted: false,
            instructions: 0,
            changed: false,
            raised: Exception::Undefined,
            last_exception: None,
        }
    }
}

impl Cpu {
    pub fn cpsr(&self) -> u32 {
        (self.n as u32) << 31
            | (self.z as u32) << 30
            | (self.c as u32) << 29
            | (self.v as u32) << 28
            | (self.q as u32) << 27
            | if self.thumb { T } else { 0 }
            | self.control
    }

    pub fn set_cpsr(&mut self, v: u32) {
        self.set_flags(v);
        self.thumb = v & T != 0;
        let mode = v & 0x1f;
        let (old, new) = (bank(self.mode()), bank(mode));
        if old != new {
            self.banked[old] = [self.r[13], self.r[14]];
            [self.r[13], self.r[14]] = self.banked[new];
            if (old == 1) != (new == 1) {
                let (save, load) = ((old == 1) as usize, (new == 1) as usize);
                self.low_banked[save].copy_from_slice(&self.r[8..13]);
                self.r[8..13].copy_from_slice(&self.low_banked[load]);
            }
        }
        self.control = v & (I | F | 0x1f);
        self.changed = true;
    }

    fn set_flags(&mut self, v: u32) {
        self.n = v >> 31 != 0;
        self.z = v & 1 << 30 != 0;
        self.c = v & 1 << 29 != 0;
        self.v = v & 1 << 28 != 0;
        self.q = v & 1 << 27 != 0;
    }

    pub fn mode(&self) -> u32 {
        self.control & 0x1f
    }
    fn privileged(&self) -> bool {
        self.mode() != USR
    }
    pub fn irq_enabled(&self) -> bool {
        self.control & I == 0
    }
    pub fn fiq_enabled(&self) -> bool {
        self.control & F == 0
    }
    pub fn spsr(&self) -> u32 {
        self.spsr[bank(self.mode())]
    }
    fn set_spsr(&mut self, v: u32) {
        self.spsr[bank(self.mode())] = v;
    }

    /// Start executing at `address`; bit 0 selects Thumb.
    pub fn jump(&mut self, address: u32) {
        self.thumb = address & 1 != 0;
        self.pc = address & if self.thumb { !1 } else { !3 };
    }

    fn enter(&mut self, vector: u32, mode: u32, link: u32, mask: u32) {
        let saved = self.cpsr();
        self.set_cpsr(saved & !(0x1f | T) | mode | I | mask);
        self.set_spsr(saved);
        self.r[14] = link;
        self.pc = vector | if self.mmu.high_vectors() { 0xffff_0000 } else { 0 };
        self.halted = false;
    }

    pub fn interrupt(&mut self) {
        self.enter(0x18, IRQ, self.pc.wrapping_add(4), 0);
    }
    pub fn fast_interrupt(&mut self) {
        self.enter(0x1c, FIQ, self.pc.wrapping_add(4), F);
    }

    /// Take the exception raised by the instruction at `self.at`.
    #[cold]
    #[inline(never)]
    fn raise(&mut self, e: Exception) {
        self.last_exception = Some((e, self.at));
        let next = self.at.wrapping_add(if self.thumb { 2 } else { 4 });
        match e {
            Exception::Undefined => self.enter(0x04, UND, next, 0),
            Exception::Swi => self.enter(0x08, SVC, next, 0),
            Exception::Bkpt => {
                self.mmu.set_prefetch_fault(2);
                self.enter(0x0c, ABT, self.at.wrapping_add(4), 0)
            }
            Exception::PrefetchAbort { status, .. } => {
                self.mmu.set_prefetch_fault(status);
                self.enter(0x0c, ABT, self.at.wrapping_add(4), 0)
            }
            Exception::DataAbort { status, address } => {
                self.mmu.set_data_fault(status, address);
                self.enter(0x10, ABT, self.at.wrapping_add(8), 0)
            }
        }
    }

    #[cold]
    fn fault<T>(&mut self, e: Exception) -> Mem<T> {
        self.raised = e;
        Err(Raised)
    }

    /// Execute one instruction. Returns the exception it raised, if any (already taken).
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> Option<Exception> {
        self.instructions += 1;
        let at = self.pc;
        match self.code(bus, at) {
            Ok(pa) => {
                let word = bus.fetch32(pa & !3);
                self.at = at;
                let raised = self.execute(bus, if self.thumb { word >> ((at & 2) * 8) & 0xffff } else { word });
                raised.then_some(self.raised)
            }
            Err(status) => {
                self.at = at;
                self.r[15] = at.wrapping_add(if self.thumb { 4 } else { 8 });
                let e = Exception::PrefetchAbort { status, address: at & !3 };
                self.raise(e);
                Some(e)
            }
        }
    }

    /// Where the instruction at an address is, or the fault status.
    #[inline(always)]
    pub(crate) fn code<B: Bus>(&mut self, bus: &mut B, at: u32) -> Result<u32, u32> {
        self.mmu.fetch(bus, at, self.privileged())
    }

    /// Execute the instruction at `pc`, which has been fetched. The caller sets `at` when it is done.
    /// Returns whether it raised an exception.
    #[inline(always)]
    pub(crate) fn execute<B: Bus>(&mut self, bus: &mut B, op: u32) -> bool {
        let at = self.pc;
        let result = if self.thumb {
            self.pc = at.wrapping_add(2);
            self.r[15] = at.wrapping_add(4);
            self.thumb_op(bus, op)
        } else {
            self.pc = at.wrapping_add(4);
            self.r[15] = at.wrapping_add(8);
            let cond = op >> 28;
            if cond == 14 || cond != 15 && self.condition(cond) {
                self.arm_op(bus, op)
            } else if cond == 15 {
                self.unconditional(op)
            } else {
                Ok(())
            }
        };
        if result.is_err() {
            self.at = at;
            self.raise(self.raised);
        }
        result.is_err()
    }

    #[inline(always)]
    fn data<B: Bus>(&mut self, bus: &mut B, va: u32, write: bool, privileged: bool, size: u32) -> Mem<u32> {
        if va & (size - 1) != 0 && self.mmu.alignment_checked() {
            return self.fault(Exception::DataAbort { status: 1, address: va });
        }
        let va = va & !(size - 1);
        match self.mmu.translate(bus, va, write, privileged) {
            Ok(pa) => Ok(pa),
            Err(status) => self.fault(Exception::DataAbort { status, address: va }),
        }
    }

    #[inline(always)]
    fn load8<B: Bus>(&mut self, bus: &mut B, va: u32) -> Mem<u32> {
        let pa = self.data(bus, va, false, self.privileged(), 1)?;
        Ok(bus.read8(pa) as u32)
    }
    #[inline(always)]
    fn load16<B: Bus>(&mut self, bus: &mut B, va: u32) -> Mem<u32> {
        let pa = self.data(bus, va, false, self.privileged(), 2)?;
        Ok(bus.read16(pa) as u32)
    }
    /// Unaligned word loads rotate, as on every core before ARMv6.
    #[inline(always)]
    fn load32<B: Bus>(&mut self, bus: &mut B, va: u32) -> Mem<u32> {
        let pa = self.data(bus, va, false, self.privileged(), 4)?;
        Ok(bus.read32(pa).rotate_right((va & 3) * 8))
    }
    #[inline(always)]
    fn store8<B: Bus>(&mut self, bus: &mut B, va: u32, v: u32) -> Exec {
        let pa = self.data(bus, va, true, self.privileged(), 1)?;
        bus.write8(pa, v as u8);
        Ok(())
    }
    #[inline(always)]
    fn store16<B: Bus>(&mut self, bus: &mut B, va: u32, v: u32) -> Exec {
        let pa = self.data(bus, va, true, self.privileged(), 2)?;
        bus.write16(pa, v as u16);
        Ok(())
    }
    #[inline(always)]
    fn store32<B: Bus>(&mut self, bus: &mut B, va: u32, v: u32) -> Exec {
        let pa = self.data(bus, va, true, self.privileged(), 4)?;
        bus.write32(pa, v);
        Ok(())
    }

    /// Physical address a privileged read of `va` would use.
    pub fn physical<B: Bus>(&mut self, bus: &mut B, va: u32) -> Option<u32> {
        self.mmu.translate(bus, va, false, true).ok()
    }

    /// Side-effect-free virtual read for debuggers; only for RAM and flash addresses.
    pub fn peek32<B: Bus>(&mut self, bus: &mut B, va: u32) -> Option<u32> {
        let pa = self.mmu.translate(bus, va & !3, false, true).ok()?;
        Some(bus.fetch32(pa))
    }

    // ---- shared arithmetic ----

    fn nz(&mut self, v: u32) {
        self.n = v >> 31 != 0;
        self.z = v == 0;
    }
    #[inline]
    fn adc_flags(&mut self, a: u32, b: u32, carry: bool) -> u32 {
        let wide = a as u64 + b as u64 + carry as u64;
        let v = wide as u32;
        self.nz(v);
        self.c = wide >> 32 != 0;
        self.v = (a ^ v) & (b ^ v) & 1 << 31 != 0;
        v
    }
    #[inline]
    fn sub_flags(&mut self, a: u32, b: u32) -> u32 {
        self.adc_flags(a, !b, true)
    }

    #[inline]
    fn condition(&self, cond: u32) -> bool {
        match cond {
            0 => self.z,
            1 => !self.z,
            2 => self.c,
            3 => !self.c,
            4 => self.n,
            5 => !self.n,
            6 => self.v,
            7 => !self.v,
            8 => self.c && !self.z,
            9 => !self.c || self.z,
            10 => self.n == self.v,
            11 => self.n != self.v,
            12 => !self.z && self.n == self.v,
            13 => self.z || self.n != self.v,
            _ => true,
        }
    }

    /// Shift by a register amount (0..=255). Returns the value and carry-out.
    fn shift(&self, kind: u32, v: u32, by: u32) -> (u32, bool) {
        if by == 0 {
            return (v, self.c);
        }
        match kind {
            0 if by < 32 => (v << by, v >> (32 - by) & 1 != 0),
            0 => (0, by == 32 && v & 1 != 0),
            1 if by < 32 => (v >> by, v >> (by - 1) & 1 != 0),
            1 => (0, by == 32 && v >> 31 != 0),
            2 if by < 32 => (((v as i32) >> by) as u32, v >> (by - 1) & 1 != 0),
            2 => (((v as i32) >> 31) as u32, v >> 31 != 0),
            _ => {
                let r = v.rotate_right(by & 31);
                (r, r >> 31 != 0)
            }
        }
    }

    /// Shift by an immediate, where 0 encodes LSR/ASR #32 and RRX.
    #[inline]
    fn shift_imm(&self, kind: u32, v: u32, by: u32) -> (u32, bool) {
        match (kind, by) {
            (0, 0) => (v, self.c),
            (1 | 2, 0) => self.shift(kind, v, 32),
            (3, 0) => ((self.c as u32) << 31 | v >> 1, v & 1 != 0),
            _ => self.shift(kind, v, by),
        }
    }
}

impl Cpu {
    /// Point the MMU at a translation table without enabling it.
    pub fn mmu_setup(&mut self, table: u32, domains: u32) {
        self.mmu.write(2, 0, 0, 0, table);
        self.mmu.write(3, 0, 0, 0, domains);
    }
}

crate::state::state!(Cpu { r, pc, at, n, z, c, v, q, thumb, control, banked, low_banked, spsr, mmu, halted, instructions } skip { last_exception, changed, raised });

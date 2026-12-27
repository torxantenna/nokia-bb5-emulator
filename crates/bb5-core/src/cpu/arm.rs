use super::*;

impl Cpu {
    #[inline]
    fn reg(&self, op: u32, at: u32) -> u32 {
        self.r[(op >> at & 15) as usize]
    }

    /// Write a loaded or moved value; the PC interworks when `exchange` is set.
    #[inline]
    fn put(&mut self, rd: usize, v: u32, exchange: bool) {
        if rd != 15 {
            self.r[rd] = v;
        } else if exchange {
            self.jump(v);
        } else {
            self.pc = v & !3;
        }
    }

    /// Any instruction whose condition holds.
    #[inline(always)]
    pub(super) fn arm_op<B: Bus>(&mut self, bus: &mut B, op: u32) -> Exec {
        match op >> 25 & 7 {
            0 if op & 0x90 == 0x90 => self.multiply_or_extra(bus, op),
            0 if op & 0x0190_0000 == 0x0100_0000 => self.misc(op),
            0 => {
                let (kind, rm) = (op >> 5 & 3, op & 15);
                if op & 0x10 == 0 {
                    let (b, c) = self.shift_imm(kind, self.r[rm as usize], op >> 7 & 31);
                    self.alu(op, self.reg(op, 16), b, c)
                } else {
                    // A register-specified shift reads the PC one word later.
                    let late = |r: u32, v: u32| if r == 15 { v.wrapping_add(4) } else { v };
                    let v = late(rm, self.r[rm as usize]);
                    let (b, c) = self.shift(kind, v, self.reg(op, 8) & 0xff);
                    let rn = op >> 16 & 15;
                    self.alu(op, late(rn, self.r[rn as usize]), b, c)
                }
            }
            1 => {
                let rot = op >> 7 & 30;
                let b = (op & 0xff).rotate_right(rot);
                if op & 0x0190_0000 == 0x0100_0000 {
                    return if op & 1 << 21 != 0 { self.write_psr(op, b) } else { self.fault(Exception::Undefined) };
                }
                self.alu(op, self.reg(op, 16), b, if rot == 0 { self.c } else { b >> 31 != 0 })
            }
            2 => self.single(bus, op, op & 0xfff),
            3 if op & 0x10 != 0 => self.fault(Exception::Undefined),
            3 => {
                let offset = self.shift_imm(op >> 5 & 3, self.reg(op, 0), op >> 7 & 31).0;
                self.single(bus, op, offset)
            }
            4 => self.block(bus, op),
            5 => {
                if op & 1 << 24 != 0 {
                    self.r[14] = self.pc;
                }
                self.pc = self.r[15].wrapping_add(((op << 8) as i32 >> 6) as u32);
                Ok(())
            }
            6 => self.fault(Exception::Undefined),
            _ if op & 1 << 24 != 0 => self.fault(Exception::Swi),
            _ => self.coprocessor(op),
        }
    }

    #[cold]
    pub(super) fn unconditional(&mut self, op: u32) -> Exec {
        match op >> 25 & 7 {
            // PLD
            2 | 3 if op & 0x0d70_f000 == 0x0550_f000 => Ok(()),
            // BLX immediate
            5 => {
                self.r[14] = self.pc;
                let target = self.r[15].wrapping_add(((op << 8) as i32 >> 6) as u32);
                self.jump(target | (op >> 23 & 2) | 1);
                Ok(())
            }
            _ => self.fault(Exception::Undefined),
        }
    }

    #[inline(always)]
    fn alu(&mut self, op: u32, a: u32, b: u32, shift_carry: bool) -> Exec {
        let code = op >> 21 & 15;
        let rd = (op >> 12 & 15) as usize;
        let carry = self.c;
        if op & 1 << 20 == 0 {
            let v = match code {
                0 => a & b,
                1 => a ^ b,
                2 => a.wrapping_sub(b),
                3 => b.wrapping_sub(a),
                4 => a.wrapping_add(b),
                5 => a.wrapping_add(b).wrapping_add(carry as u32),
                6 => a.wrapping_add(!b).wrapping_add(carry as u32),
                7 => b.wrapping_add(!a).wrapping_add(carry as u32),
                12 => a | b,
                13 => b,
                14 => a & !b,
                _ => !b,
            };
            self.put(rd, v, false);
            return Ok(());
        }
        if rd == 15 && !(8..12).contains(&code) {
            // Exception return: result to PC, SPSR to CPSR.
            let v = match code {
                0 => a & b,
                1 => a ^ b,
                2 => a.wrapping_sub(b),
                3 => b.wrapping_sub(a),
                4 => a.wrapping_add(b),
                5 => a.wrapping_add(b).wrapping_add(carry as u32),
                6 => a.wrapping_add(!b).wrapping_add(carry as u32),
                7 => b.wrapping_add(!a).wrapping_add(carry as u32),
                12 => a | b,
                13 => b,
                14 => a & !b,
                _ => !b,
            };
            self.set_cpsr(self.spsr());
            self.pc = v & if self.thumb { !1 } else { !3 };
            return Ok(());
        }
        let v = match code {
            2 | 10 => self.sub_flags(a, b),
            3 => self.sub_flags(b, a),
            4 | 11 => self.adc_flags(a, b, false),
            5 => self.adc_flags(a, b, carry),
            6 => self.adc_flags(a, !b, carry),
            7 => self.adc_flags(b, !a, carry),
            _ => {
                let v = match code {
                    0 | 8 => a & b,
                    1 | 9 => a ^ b,
                    12 => a | b,
                    13 => b,
                    14 => a & !b,
                    _ => !b,
                };
                self.nz(v);
                self.c = shift_carry;
                v
            }
        };
        if !(8..12).contains(&code) {
            self.r[rd] = v;
        }
        Ok(())
    }

    fn write_psr(&mut self, op: u32, v: u32) -> Exec {
        let mut mask = 0;
        for (bit, field) in [(16, 0xff), (17, 0xff00), (18, 0xff_0000), (19, 0xff00_0000u32)] {
            if op >> bit & 1 != 0 {
                mask |= field;
            }
        }
        if op & 1 << 22 != 0 {
            let old = self.spsr();
            self.set_spsr(old & !mask | v & mask);
        } else {
            if !self.privileged() {
                mask &= 0xff00_0000;
            }
            // The T bit cannot be changed this way.
            let mask = mask & !T;
            self.set_cpsr(self.cpsr() & !mask | v & mask);
        }
        Ok(())
    }

    #[inline(always)]
    fn misc(&mut self, op: u32) -> Exec {
        let rd = (op >> 12 & 15) as usize;
        let rm = self.reg(op, 0);
        match (op >> 4 & 15, op >> 21 & 3) {
            (0, 0) => self.r[rd] = self.cpsr(),
            (0, 2) => self.r[rd] = self.spsr(),
            (0, _) => return self.write_psr(op, rm),
            (1, 1) => self.jump(rm),
            (1, 3) => self.r[rd] = rm.leading_zeros(),
            // BXJ without a Jazelle handler behaves as BX.
            (2, 1) => self.jump(rm),
            (3, 1) => {
                self.r[14] = self.pc;
                self.jump(rm);
            }
            (5, kind) => {
                let rn = self.reg(op, 16);
                let sat = |cpu: &mut Self, v: i64| {
                    let clamped = v.clamp(i32::MIN as i64, i32::MAX as i64);
                    cpu.q |= clamped != v;
                    clamped as i32 as i64
                };
                let (m, mut n) = (rm as i32 as i64, rn as i32 as i64);
                if kind & 2 != 0 {
                    n = sat(self, n * 2);
                }
                self.r[rd] = sat(self, if kind & 1 == 0 { m + n } else { m - n }) as u32;
            }
            (7, 1) => return self.fault(Exception::Bkpt),
            (y, kind) if y & 9 == 8 => self.multiply_half(op, kind),
            _ => return self.fault(Exception::Undefined),
        }
        Ok(())
    }

    /// SMLAxy, SMLAWy, SMULWy, SMLALxy, SMULxy.
    #[inline(always)]
    fn multiply_half(&mut self, op: u32, kind: u32) {
        let rd = (op >> 16 & 15) as usize;
        let (rm, rs, rn) = (self.reg(op, 0), self.reg(op, 8), self.reg(op, 12));
        let half = |v: u32, top: bool| if top { (v as i32 >> 16) as i64 } else { v as i16 as i64 };
        let (x, y) = (op & 0x20 != 0, op & 0x40 != 0);
        let accumulate = |cpu: &mut Self, product: i32| {
            let (v, over) = product.overflowing_add(rn as i32);
            cpu.q |= over;
            cpu.r[rd] = v as u32;
        };
        match kind {
            0 => accumulate(self, (half(rm, x) * half(rs, y)) as i32),
            1 => {
                let product = ((rm as i32 as i64 * half(rs, y)) >> 16) as i32;
                if x {
                    self.r[rd] = product as u32;
                } else {
                    accumulate(self, product);
                }
            }
            2 => {
                let lo = (op >> 12 & 15) as usize;
                let sum = ((self.r[rd] as u64) << 32 | self.r[lo] as u64)
                    .wrapping_add((half(rm, x) * half(rs, y)) as u64);
                self.r[lo] = sum as u32;
                self.r[rd] = (sum >> 32) as u32;
            }
            _ => self.r[rd] = (half(rm, x) * half(rs, y)) as u32,
        }
    }

    #[inline(always)]
    fn multiply_or_extra<B: Bus>(&mut self, bus: &mut B, op: u32) -> Exec {
        if op & 0x60 != 0 {
            return self.extra(bus, op);
        }
        let (rm, rs) = (self.reg(op, 0), self.reg(op, 8));
        let hi = (op >> 16 & 15) as usize;
        let lo = (op >> 12 & 15) as usize;
        match op >> 21 & 15 {
            k @ 0..=1 => {
                let v = rm.wrapping_mul(rs).wrapping_add(if k == 1 { self.r[lo] } else { 0 });
                self.r[hi] = v;
                if op & 1 << 20 != 0 {
                    self.nz(v);
                }
            }
            k @ 4..=7 => {
                let product = if k & 2 == 0 {
                    rm as u64 * rs as u64
                } else {
                    (rm as i32 as i64 * rs as i32 as i64) as u64
                };
                let add = if k & 1 != 0 { (self.r[hi] as u64) << 32 | self.r[lo] as u64 } else { 0 };
                let v = product.wrapping_add(add);
                self.r[lo] = v as u32;
                self.r[hi] = (v >> 32) as u32;
                if op & 1 << 20 != 0 {
                    self.n = v >> 63 != 0;
                    self.z = v == 0;
                }
            }
            // SWP, SWPB
            8 | 10 if op & 1 << 20 == 0 => {
                let at = self.r[hi];
                let old = if op & 1 << 22 != 0 {
                    let old = self.load8(bus, at)?;
                    self.store8(bus, at, rm)?;
                    old
                } else {
                    let old = self.load32(bus, at)?;
                    self.store32(bus, at, rm)?;
                    old
                };
                self.r[lo] = old;
            }
            _ => return self.fault(Exception::Undefined),
        }
        Ok(())
    }

    /// Halfword, signed and doubleword transfers.
    #[inline(always)]
    fn extra<B: Bus>(&mut self, bus: &mut B, op: u32) -> Exec {
        let rn = (op >> 16 & 15) as usize;
        let rd = (op >> 12 & 15) as usize;
        let offset = if op & 1 << 22 != 0 { op >> 4 & 0xf0 | op & 15 } else { self.reg(op, 0) };
        let base = self.r[rn];
        let moved = if op & 1 << 23 != 0 { base.wrapping_add(offset) } else { base.wrapping_sub(offset) };
        let pre = op & 1 << 24 != 0;
        let at = if pre { moved } else { base };
        let mut loaded = None;
        match (op >> 20 & 1, op >> 5 & 3) {
            (0, 1) => self.store16(bus, at, self.r[rd])?,
            (0, _) if rd & 1 != 0 => return self.fault(Exception::Undefined),
            (0, 2) => {
                let lo = self.load32(bus, at)?;
                loaded = Some((lo, Some(self.load32(bus, at.wrapping_add(4))?)));
            }
            (0, _) => {
                self.store32(bus, at, self.r[rd])?;
                self.store32(bus, at.wrapping_add(4), self.r[rd | 1])?;
            }
            (_, 1) => loaded = Some((self.load16(bus, at)?, None)),
            (_, 2) => loaded = Some((self.load8(bus, at)? as i8 as u32, None)),
            _ => loaded = Some((self.load16(bus, at)? as i16 as u32, None)),
        }
        if !pre || op & 1 << 21 != 0 {
            self.r[rn] = moved;
        }
        if let Some((lo, hi)) = loaded {
            self.put(rd, lo, true);
            if let Some(hi) = hi {
                self.put(rd | 1, hi, true);
            }
        }
        Ok(())
    }

    /// LDR, STR, LDRB, STRB and their user-mode (T) forms.
    #[inline(always)]
    fn single<B: Bus>(&mut self, bus: &mut B, op: u32, offset: u32) -> Exec {
        let rn = (op >> 16 & 15) as usize;
        let rd = (op >> 12 & 15) as usize;
        let base = self.r[rn];
        let moved = if op & 1 << 23 != 0 { base.wrapping_add(offset) } else { base.wrapping_sub(offset) };
        let pre = op & 1 << 24 != 0;
        let at = if pre { moved } else { base };
        let writeback = !pre || op & 1 << 21 != 0;
        let privileged = self.privileged() && (pre || op & 1 << 21 == 0);
        let byte = op & 1 << 22 != 0;
        let load = op & 1 << 20 != 0;
        let pa = self.data(bus, at, !load, privileged, if byte { 1 } else { 4 })?;
        if load {
            let v = if byte { bus.read8(pa) as u32 } else { bus.read32(pa).rotate_right((at & 3) * 8) };
            if writeback {
                self.r[rn] = moved;
            }
            self.put(rd, v, true);
        } else {
            if byte {
                bus.write8(pa, self.r[rd] as u8);
            } else {
                bus.write32(pa, self.r[rd]);
            }
            if writeback {
                self.r[rn] = moved;
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn block<B: Bus>(&mut self, bus: &mut B, op: u32) -> Exec {
        let rn = (op >> 16 & 15) as usize;
        let list = op & 0xffff;
        let load = op & 1 << 20 != 0;
        let size = list.count_ones() * 4;
        let base = self.r[rn];
        let up = op & 1 << 23 != 0;
        let moved = if up { base.wrapping_add(size) } else { base.wrapping_sub(size) };
        let lowest = if up { base } else { moved };
        // IB and DA start one word above the lowest address.
        let mut at = if (op & 1 << 24 != 0) == up { lowest.wrapping_add(4) } else { lowest } & !3;
        let special = op & 1 << 22 != 0;
        let restore = special && load && list & 1 << 15 != 0;
        let user_bank = special && !restore;
        let saved = self.cpsr();
        let privileged = self.privileged();
        let writeback = op & 1 << 21 != 0;

        if load {
            // Read everything first so an abort leaves the registers untouched.
            let mut values = [0u32; 16];
            for (i, v) in values.iter_mut().enumerate() {
                if list >> i & 1 != 0 {
                    let pa = self.data(bus, at, false, privileged, 4)?;
                    *v = bus.read32(pa);
                    at = at.wrapping_add(4);
                }
            }
            if writeback {
                self.r[rn] = moved;
            }
            if user_bank {
                self.set_cpsr(saved & !0x1f | SYS);
            }
            for (i, v) in values.iter().enumerate().take(15) {
                if list >> i & 1 != 0 {
                    self.r[i] = *v;
                }
            }
            if user_bank {
                self.set_cpsr(saved);
            }
            if restore {
                self.set_cpsr(self.spsr());
                self.pc = values[15] & if self.thumb { !1 } else { !3 };
            } else if list & 1 << 15 != 0 {
                self.jump(values[15]);
            }
        } else {
            let first = list.trailing_zeros() as usize;
            for i in 0..16 {
                if list >> i & 1 != 0 {
                    let v = if user_bank && (8..15).contains(&i) {
                        self.set_cpsr(saved & !0x1f | SYS);
                        let v = self.r[i];
                        self.set_cpsr(saved);
                        v
                    } else if i == rn && writeback && i != first {
                        moved
                    } else {
                        self.r[i]
                    };
                    let pa = self.data(bus, at, true, privileged, 4)?;
                    bus.write32(pa, v);
                    at = at.wrapping_add(4);
                }
            }
            if writeback {
                self.r[rn] = moved;
            }
        }
        Ok(())
    }

    fn coprocessor(&mut self, op: u32) -> Exec {
        // Jazelle registers (CP14, opcode 7). This is the architecture's trivial implementation:
        // they read as zero, ignore writes, and BXJ always takes the software path.
        if op >> 8 & 15 == 14 && op & 0x10 != 0 && op >> 21 & 7 == 7 {
            let rd = (op >> 12 & 15) as usize;
            if op & 1 << 20 != 0 && rd != 15 {
                self.r[rd] = 0;
            }
            return Ok(());
        }
        // Otherwise only CP15 register transfers exist on this core.
        if op >> 8 & 15 != 15 || op & 0x10 == 0 || !self.privileged() {
            return self.fault(Exception::Undefined);
        }
        let (op1, crn, crm, op2) = (op >> 21 & 7, op >> 16 & 15, op & 15, op >> 5 & 7);
        let rd = (op >> 12 & 15) as usize;
        if op & 1 << 20 != 0 {
            let Some(v) = self.mmu.read(crn, op1, crm, op2) else { return self.fault(Exception::Undefined) };
            if rd == 15 {
                self.n = v >> 31 != 0;
                self.z = v & 1 << 30 != 0;
                self.c = v & 1 << 29 != 0;
                self.v = v & 1 << 28 != 0;
            } else {
                self.r[rd] = v;
            }
        } else {
            let Some(halted) = self.mmu.write(crn, op1, crm, op2, self.r[rd]) else { return self.fault(Exception::Undefined) };
            // Not for the caches: the firmware cleans a line every few instructions.
            self.changed |= halted || matches!(crn, 1..=3 | 8 | 13);
            self.halted = halted;
        }
        Ok(())
    }
}

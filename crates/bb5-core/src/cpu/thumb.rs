use super::*;

impl Cpu {
    #[inline(always)]
    pub(super) fn thumb_op<B: Bus>(&mut self, bus: &mut B, op: u32) -> Exec {
        let lo = |at: u32| (op >> at & 7) as usize;
        let (rd, rs) = (lo(0), lo(3));
        let r8 = lo(8);
        let imm8 = op & 0xff;
        let imm5 = op >> 6 & 31;
        match op >> 11 {
            k @ 0..=2 => {
                let (v, c) = self.shift_imm(k, self.r[rs], imm5);
                self.r[rd] = v;
                self.nz(v);
                self.c = c;
            }
            3 => {
                let a = self.r[rs];
                let b = if op & 1 << 10 != 0 { op >> 6 & 7 } else { self.r[lo(6)] };
                self.r[rd] = if op & 1 << 9 != 0 { self.sub_flags(a, b) } else { self.adc_flags(a, b, false) };
            }
            4 => {
                self.r[r8] = imm8;
                self.nz(imm8);
            }
            5 => {
                self.sub_flags(self.r[r8], imm8);
            }
            6 => self.r[r8] = self.adc_flags(self.r[r8], imm8, false),
            7 => self.r[r8] = self.sub_flags(self.r[r8], imm8),
            8 if op & 1 << 10 == 0 => self.thumb_alu(op >> 6 & 15, rd, rs),
            8 => {
                let d = (op & 7 | op >> 4 & 8) as usize;
                let s = self.r[(op >> 3 & 15) as usize];
                match op >> 8 & 3 {
                    0 | 2 => {
                        let v = if op >> 8 & 3 == 0 { self.r[d].wrapping_add(s) } else { s };
                        if d == 15 {
                            self.pc = v & !1;
                        } else {
                            self.r[d] = v;
                        }
                    }
                    1 => {
                        self.sub_flags(self.r[d], s);
                    }
                    _ => {
                        if op & 0x80 != 0 {
                            self.r[14] = self.pc | 1;
                        }
                        self.jump(s);
                    }
                }
            }
            9 => {
                let at = (self.r[15] & !3).wrapping_add(imm8 * 4);
                self.r[r8] = self.load32(bus, at)?;
            }
            10 | 11 => {
                let at = self.r[rs].wrapping_add(self.r[lo(6)]);
                match op >> 9 & 7 {
                    0 => self.store32(bus, at, self.r[rd])?,
                    1 => self.store16(bus, at, self.r[rd])?,
                    2 => self.store8(bus, at, self.r[rd])?,
                    3 => self.r[rd] = self.load8(bus, at)? as i8 as u32,
                    4 => self.r[rd] = self.load32(bus, at)?,
                    5 => self.r[rd] = self.load16(bus, at)?,
                    6 => self.r[rd] = self.load8(bus, at)?,
                    _ => self.r[rd] = self.load16(bus, at)? as i16 as u32,
                }
            }
            12 => self.store32(bus, self.r[rs].wrapping_add(imm5 * 4), self.r[rd])?,
            13 => self.r[rd] = self.load32(bus, self.r[rs].wrapping_add(imm5 * 4))?,
            14 => self.store8(bus, self.r[rs].wrapping_add(imm5), self.r[rd])?,
            15 => self.r[rd] = self.load8(bus, self.r[rs].wrapping_add(imm5))?,
            16 => self.store16(bus, self.r[rs].wrapping_add(imm5 * 2), self.r[rd])?,
            17 => self.r[rd] = self.load16(bus, self.r[rs].wrapping_add(imm5 * 2))?,
            18 => self.store32(bus, self.r[13].wrapping_add(imm8 * 4), self.r[r8])?,
            19 => self.r[r8] = self.load32(bus, self.r[13].wrapping_add(imm8 * 4))?,
            20 => self.r[r8] = (self.r[15] & !3).wrapping_add(imm8 * 4),
            21 => self.r[r8] = self.r[13].wrapping_add(imm8 * 4),
            22 | 23 => return self.thumb_misc(bus, op),
            24 => {
                let base = self.r[r8];
                let moved = base.wrapping_add(imm8.count_ones() * 4);
                let mut at = base & !3;
                for i in 0..8 {
                    if imm8 >> i & 1 != 0 {
                        let first = imm8.trailing_zeros() == i;
                        let v = if i as usize == r8 && !first { moved } else { self.r[i as usize] };
                        let pa = self.data(bus, at, true, self.privileged(), 4)?;
                        bus.write32(pa, v);
                        at = at.wrapping_add(4);
                    }
                }
                self.r[r8] = moved;
            }
            25 => {
                let base = self.r[r8];
                self.load_list(bus, base, imm8)?;
                if imm8 >> r8 & 1 == 0 {
                    self.r[r8] = base.wrapping_add(imm8.count_ones() * 4);
                }
            }
            26 | 27 => match op >> 8 & 15 {
                14 => return self.fault(Exception::Undefined),
                15 => return self.fault(Exception::Swi),
                cond => {
                    if self.condition(cond) {
                        self.pc = self.r[15].wrapping_add((imm8 as i8 as i32 * 2) as u32);
                    }
                }
            },
            28 => self.pc = self.r[15].wrapping_add(((op << 21) as i32 >> 20) as u32),
            30 => self.r[14] = self.r[15].wrapping_add(((op << 21) as i32 >> 9) as u32),
            // BL and BLX suffixes.
            k => {
                if k == 29 && op & 1 != 0 {
                    return self.fault(Exception::Undefined);
                }
                let target = self.r[14].wrapping_add((op & 0x7ff) * 2);
                self.r[14] = self.pc | 1;
                self.jump(if k == 31 { target | 1 } else { target & !3 });
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn thumb_alu(&mut self, code: u32, rd: usize, rs: usize) {
        let (a, b) = (self.r[rd], self.r[rs]);
        let v = match code {
            0 | 8 => a & b,
            1 => a ^ b,
            2..=4 | 7 => {
                let kind = if code == 7 { 3 } else { code - 2 };
                let (v, c) = self.shift(kind, a, b & 0xff);
                self.c = c;
                v
            }
            5 => {
                self.r[rd] = self.adc_flags(a, b, self.c);
                return;
            }
            6 => {
                self.r[rd] = self.adc_flags(a, !b, self.c);
                return;
            }
            9 => {
                self.r[rd] = self.sub_flags(0, b);
                return;
            }
            10 => {
                self.sub_flags(a, b);
                return;
            }
            11 => {
                self.adc_flags(a, b, false);
                return;
            }
            12 => a | b,
            13 => a.wrapping_mul(b),
            14 => a & !b,
            _ => !b,
        };
        self.nz(v);
        if code != 8 {
            self.r[rd] = v;
        }
    }

    fn load_list<B: Bus>(&mut self, bus: &mut B, base: u32, list: u32) -> Exec {
        let mut values = [0u32; 8];
        let mut at = base & !3;
        for (i, v) in values.iter_mut().enumerate() {
            if list >> i & 1 != 0 {
                let pa = self.data(bus, at, false, self.privileged(), 4)?;
                *v = bus.read32(pa);
                at = at.wrapping_add(4);
            }
        }
        for (i, v) in values.iter().enumerate() {
            if list >> i & 1 != 0 {
                self.r[i] = *v;
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn thumb_misc<B: Bus>(&mut self, bus: &mut B, op: u32) -> Exec {
        let list = op & 0xff;
        let count = list.count_ones() * 4;
        match op >> 8 & 15 {
            0 => {
                let by = (op & 0x7f) * 4;
                let sp = self.r[13];
                self.r[13] = if op & 0x80 != 0 { sp.wrapping_sub(by) } else { sp.wrapping_add(by) };
            }
            k @ (4 | 5) => {
                let extra = (k & 1) * 4;
                let base = self.r[13].wrapping_sub(count + extra);
                let mut at = base & !3;
                for i in (0..8).filter(|i| list >> i & 1 != 0).chain((k == 5).then_some(14)) {
                    let pa = self.data(bus, at, true, self.privileged(), 4)?;
                    bus.write32(pa, self.r[i]);
                    at = at.wrapping_add(4);
                }
                self.r[13] = base;
            }
            k @ (12 | 13) => {
                let base = self.r[13];
                let top = base.wrapping_add(count);
                if k == 13 {
                    let pa = self.data(bus, top & !3, false, self.privileged(), 4)?;
                    let target = bus.read32(pa);
                    self.load_list(bus, base, list)?;
                    self.r[13] = top.wrapping_add(4);
                    self.jump(target);
                } else {
                    self.load_list(bus, base, list)?;
                    self.r[13] = top;
                }
            }
            14 => return self.fault(Exception::Bkpt),
            _ => return self.fault(Exception::Undefined),
        }
        Ok(())
    }
}

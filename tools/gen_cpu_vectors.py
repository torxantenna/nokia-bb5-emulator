#!/usr/bin/env python3
"""Generate random ARM926 instruction vectors with Unicorn (pip install unicorn).

usage: gen_cpu_vectors.py OUTPUT COUNT [SEED [flow]]
With "flow", what the ordinary set leaves out: branches, loads of the PC, status registers, swaps.
Record (little-endian u32): op, thumb, r0-r15 in, cpsr in, r0-r15 out, cpsr out, FNV-1a of the data page.
Unaligned accesses are rejected: Unicorn reads them straight, but ARMv5 rotates (tested by hand instead).
The data page (1 KB at DATA) starts as byte i = (i * 73 + 41) & 255.
"""
import random, struct, sys
from unicorn import *
from unicorn.arm_const import *

CODE, DATA = 0x100000, 0x200000
PAGE = bytes((i * 73 + 41) & 255 for i in range(1024))
REGS = [UC_ARM_REG_R0 + i for i in range(13)] + [UC_ARM_REG_SP, UC_ARM_REG_LR, UC_ARM_REG_PC]

def arm(r):
    f = lambda hi=14: r.randint(0, hi)
    cond = r.choice([14] * 5 + list(range(14))) << 28
    k = r.randint(0, 9)
    rd, rn, rm, rs = f(), f(), f(), f()
    if k < 4:  # data processing, all shifter forms
        code, s = r.randint(0, 15), r.randint(0, 1)
        if 8 <= code < 12: s, rd = 1, 0
        if code in (13, 15): rn = 0
        op = cond | code << 21 | s << 20 | rn << 16 | rd << 12
        form = r.randint(0, 2)
        if form == 0: return op | 1 << 25 | r.getrandbits(12)
        if form == 1: return op | r.getrandbits(7) << 5 & 0xfe0 | rm
        return op | rs << 8 | r.randint(0, 3) << 5 | 16 | rm
    if k == 4:  # multiplies
        while rd == rn or rd == rm or rn == rm: rd, rn, rm = f(), f(), f()
        c = r.choice([0, 1, 4, 5, 6, 7])
        return cond | c << 21 | r.randint(0, 1) << 20 | rn << 16 | (0 if c == 0 else rd) << 12 | rs << 8 | 0x90 | rm
    if k == 5:  # DSP multiplies, saturation, CLZ
        while rd == rn: rd, rn = f(), f()
        q = r.randint(0, 5)
        if q == 0: return cond | 0x016f0f10 | rd << 12 | rm
        if q == 1: return cond | 0x01000050 | r.randint(0, 3) << 21 | rn << 16 | rd << 12 | rm
        kind = r.randint(0, 3); x = r.randint(0, 3)
        lo = 0 if kind == 3 or (kind == 1 and x & 1) else rd
        if kind == 3 or lo == 0 and rn == 0: rn = 5
        return cond | 0x01000080 | kind << 21 | rn << 16 | lo << 12 | rs << 8 | x << 5 | rm
    base, puw = r.randint(8, 11), r.choice([(1, 0), (1, 1), (0, 0)])
    rd = r.choice([0, 1, 2, 3, 4, 5, 6, 7, 12, 14])
    bits = puw[0] << 24 | r.randint(0, 1) << 23 | puw[1] << 21 | base << 16
    if k in (6, 7):
        if k == 7:  # small register offset (r0-r2 are kept small)
            return cond | 3 << 25 | bits | r.randint(0, 5) << 20 & 0x500000 | rd << 12 | r.randint(0, 2) << 7 | r.randint(0, 2)
        return cond | 2 << 25 | bits | r.choice([0, 1, 4, 5]) << 20 | rd << 12 | r.randint(0, 127)
    if k == 8:
        l, sh = r.choice([(0, 1), (1, 1), (1, 2), (1, 3), (0, 2), (0, 3)])
        off = r.randint(0, 127)
        if sh > 1 and not l: rd, off = r.choice([0, 2, 4, 6]), off & ~7
        else: off &= ~1
        return cond | bits | l << 20 | 1 << 22 | rd << 12 | (off & 0xf0) << 4 | 0x90 | sh << 5 | off & 15
    l = r.randint(0, 1)
    lst = (r.getrandbits(15) & ~(1 << base)) or 1
    return cond | 4 << 25 | r.randint(0, 3) << 23 | r.randint(0, 1) << 21 | l << 20 | base << 16 | lst

def thumb(r):
    k = r.randint(0, 9); g = lambda: r.randint(0, 7)
    if k < 3: return r.randint(0, 0x3fff)              # shifts, add/sub, immediates
    if k < 5: return 0x4000 | r.getrandbits(10)         # ALU
    if k == 5:                                          # high-register add/cmp/mov
        op = 0x4400 | r.randint(0, 2) << 8 | r.getrandbits(8)
        return op if op >> 6 & 3 and (op >> 3 & 15) != 15 and (op & 7 | op >> 4 & 8) != 15 else 0x4401 | 1 << 6
    if k == 6: return 0x5000 | r.randint(0, 7) << 9 | r.randint(0, 2) << 6 | 5 << 3 | g()
    if k == 7: return r.choice([0x6000, 0x6800, 0x7000, 0x7800, 0x8000, 0x8800]) | r.randint(0, 31) << 6 | r.choice([5, 6]) << 3 | g()
    if k == 8: return r.choice([0x9000, 0x9800, 0xa000, 0xa800]) | g() << 8 | r.randint(0, 31)
    return r.choice([0xb000 | r.randint(0, 15), 0xb080 | r.randint(0, 15), 0xb400 | r.randint(1, 511),
                     0xbc00 | r.randint(1, 255), 0xc500 | r.randint(1, 255) & 0xdf or 1, 0xcd00 | r.randint(1, 255) & 0xdf or 1,
                     0xd000 | r.randint(0, 13) << 8 | r.getrandbits(8), 0xe000 | r.getrandbits(10)])

def arm_flow(r):
    cond = r.choice([14] * 3 + list(range(14))) << 28; f = lambda: r.randint(0, 7)
    base = r.randint(8, 11)
    return r.choice([
        cond | 5 << 25 | r.getrandbits(25),                                             # B, BL
        0xfa000000 | r.getrandbits(25),                                                 # BLX
        cond | 0x012fff10 | r.randint(0, 1) << 5 | r.randint(0, 14),                    # BX, BLX register
        cond | 0x010f0000 | f() << 12, cond | 0x0128f000 | f(), cond | 0x0328f000 | r.getrandbits(12),
        cond | 0x01000090 | r.randint(0, 1) << 22 | base << 16 | f() << 12 | f(),       # SWP
        cond | 0x0510f000 | r.randint(0, 1) << 23 | base << 16 | r.randint(0, 31) << 2, # LDR PC
        cond | 0x08108000 | r.randint(0, 3) << 23 | r.randint(0, 1) << 21 | base << 16 | r.getrandbits(8),
        cond | r.randint(0, 15) << 21 & ~(3 << 23) | 15 << 16 | f() << 12 | r.choice([0, 1 << 25]) | f(),  # with the PC
        cond | 0x01a0f000 | f(), cond | 0x0080f000 | f() << 16 | f()])                  # to the PC

def thumb_flow(r):
    f = lambda: r.randint(0, 7)
    return r.choice([0xe000 | r.getrandbits(11), 0xf000 | r.getrandbits(11), 0xf800 | r.getrandbits(11), 0xe800 | r.getrandbits(10) << 1,
                     0x4700 | r.randint(0, 1) << 7 | r.randint(0, 14) << 3, 0xbd00 | r.getrandbits(8), 0x4478 | f(), 0x4678 | f(),
                     0x4687 | r.randint(0, 14) << 3, 0xd000 | r.randint(0, 13) << 8 | r.getrandbits(8)])

def value(r):
    return r.choice([r.getrandbits(32), r.getrandbits(8), 0, 1, 0x7fffffff, 0x80000000, 0xffffffff, r.getrandbits(32) & 0xffff00ff])

def engine(seen):
    # One engine per vector: a reused one sometimes returns stale Thumb results.
    uc = Uc(UC_ARCH_ARM, UC_MODE_ARM); uc.ctl_set_cpu_model(UC_CPU_ARM_926)
    uc.mem_map(CODE, 0x80000); uc.mem_map(DATA, 0x1000)
    uc.hook_add(UC_HOOK_INTR, lambda u, n, d: (seen.append(n), u.emu_stop()))
    uc.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, lambda u, kind, a, size, v, d: seen.append(-1) if a % size else None)
    return uc

def main():
    out, count = sys.argv[1], int(sys.argv[2])
    r = random.Random(int(sys.argv[3]) if len(sys.argv) > 3 else 1)
    seen = []
    flow = 'flow' in sys.argv
    rec = bytearray(); done = tries = 0; at = CODE
    while done < count:
        tries += 1
        t = r.random() < .4; op = (thumb_flow if flow else thumb)(r) if t else (arm_flow if flow else arm)(r)
        at += 8
        if at >= CODE + 0x7fff0: at = CODE
        uc = engine(seen)
        uc.mem_write(at, struct.pack('<I', op) if not t else struct.pack('<HH', op, 0xbf00)); uc.mem_write(DATA, PAGE)
        regs = [value(r) for _ in range(16)]
        for i in range(3): regs[i] = r.randint(0, 31) * 4 if r.random() < .5 else regs[i]
        for i in ((5, 6, 13) if t else (8, 9, 10, 11)): regs[i] = DATA + 512 + r.randint(-8, 8) * 4
        if t and op >> 9 in range(0x28, 0x30): regs[0], regs[1], regs[2] = (r.randint(0, 31) * 4 for _ in range(3))
        regs[15] = at
        cpsr = r.getrandbits(4) << 28 | 0xd3 | (0x20 if t else 0)
        uc.reg_write(UC_ARM_REG_CPSR, cpsr)
        for i in range(15): uc.reg_write(REGS[i], regs[i])
        seen.clear()
        try: uc.emu_start(at | t, 0, count=1)
        except UcError: continue
        if seen: continue
        after = [uc.reg_read(x) for x in REGS]; flags = uc.reg_read(UC_ARM_REG_CPSR)
        h = 0x811c9dc5
        for b in uc.mem_read(DATA, 1024): h = (h ^ b) * 0x01000193 & 0xffffffff
        rec += struct.pack('<37I', op, t, *regs, cpsr, *after, flags, h); done += 1
    open(out, 'wb').write(rec); print(f'{done} vectors, {tries - done} rejected')
main()

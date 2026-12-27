//! Random programs, run as the phone runs its own: many instructions at a time, with branches, exceptions,
//! two addresses for the same memory, mappings that change, and stores into the running code. What comes
//! out must not depend on how the time is divided, and is compared with what an earlier version recorded.
//! BB5_RECORD=1 records anew.

use bb5_core::cpu::{Bus, Cpu, SYS, USR};
use bb5_core::state::{hash, HASH_START};
use bb5_core::{Machine, Stop};

const RECORDED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fingerprints/cpu-programs.txt");
const RAM: u32 = 0x1000_0000;
const TABLE: u32 = RAM + 0x4000;
/// The programs are at this address, at `ALIAS` as well, and one page at a time at `PAGES`.
const CODE: u32 = 0x10_0000;
const ALIAS: u32 = 0x20_0000;
const PAGES: u32 = 0x30_0000;
const SIZE: u32 = 0x4000;

struct Random(u64);
impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    fn of<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u32) as usize]
    }
}

/// The instructions of the reference vectors, ARM and Thumb.
fn instructions() -> [Vec<u32>; 2] {
    let mut found = [vec![], vec![]];
    for record in include_bytes!("data/cpu_vectors.bin").chunks_exact(37 * 4) {
        let word = |i: usize| u32::from_le_bytes(record[i * 4..][..4].try_into().unwrap());
        found[word(1) as usize].push(word(0));
    }
    found
}

fn arm(r: &mut Random, known: &[u32]) -> u32 {
    let cond = if r.below(2) == 0 { 14 } else { r.below(15) } << 28;
    let near = |r: &mut Random| r.below(48).wrapping_sub(28) & 0xff_ffff;
    match r.below(32) {
        0..=2 => cond | 0x0a00_0000 | near(r),             // B
        3 => cond | 0x0b00_0000 | near(r),                 // BL
        4 => 0xfa00_0000 | r.below(2) << 24 | near(r),     // BLX to Thumb
        5 => cond | 0x012f_ff10 | r.below(2) << 5 | r.of(&[7, 12, 14]), // BX, BLX
        6 => cond | 0x059f_0000 | r.below(13) << 12 | r.below(256),     // LDR from after the code
        7 => cond | 0x0100_0090 | r.below(2) << 22 | r.of(&[8, 9, 10]) << 16 | r.below(8) << 12 | r.below(8), // SWP
        8 => cond | 0x010f_0000 | r.below(2) << 22 | r.below(8) << 12,  // MRS
        9 => cond | 0x0128_f000 | r.below(8),              // MSR, flags
        10 if r.below(4) == 0 => cond | 0x0321_f000 | r.of(&[0x10, 0x1f, 0x13, 0x12, 0xd3]), // MSR, mode
        11 if r.below(2) == 0 => 0xee08_0f17,              // forget the translations
        12 if r.below(4) == 0 => 0xef00_0000,              // SWI
        13 => cond | 0x0890_8000 | r.of(&[8, 9, 10, 11]) << 16 | r.below(256) | r.below(2) << 21, // LDM with the PC
        14 => cond | 0x01a0_f000 | r.of(&[7, 12, 14]),     // MOV to the PC
        15 => 0xee17_ff7a | r.below(2) << 2,              // test and clean the cache
        _ => r.of(known),
    }
}

fn thumb(r: &mut Random, known: &[u32]) -> u32 {
    match r.below(24) {
        0..=2 => 0xd000 | r.below(14) << 8 | r.below(48).wrapping_sub(28) & 0xff,
        3 => 0xe000 | r.below(48).wrapping_sub(28) & 0x7ff,
        4 => r.of(&[0xf000, 0xf7ff]),
        5 => r.of(&[0xf800, 0xe800]) | r.below(48),
        6 => 0x4700 | r.below(2) << 7 | r.of(&[7, 12, 14]) << 3,
        7 => 0x4800 | r.below(8) << 8 | r.below(64),
        8 => 0xbd00 | r.below(256),
        9 => 0x4687 | r.of(&[7, 12, 14]) << 3,
        10 if r.below(4) == 0 => r.of(&[0xdf00, 0xbe00, 0xde00]),
        _ => r.of(known),
    }
}

/// A page of the program area, for the table.
fn page(r: &mut Random) -> u32 {
    RAM + CODE + r.below(SIZE >> 12) * 0x1000 | r.of(&[0xff0, 0xff0, 0xaa0, 0x550, 0xe40]) | 2
}

fn machine() -> Machine {
    // Every exception goes on in the program, with registers from a table that is read-only here.
    let mut flash = vec![0u8; 1 << 20];
    let mut put = |at: usize, words: &[u32]| words.iter().enumerate().for_each(|(i, w)| flash[at + i * 4..][..4].copy_from_slice(&w.to_le_bytes()));
    for i in 0..8 {
        put(i * 4, &[0xea00_0000 | (0x100 + i as u32 * 0x40 - i as u32 * 4 - 8) / 4]);
        let program = [
            0xe59f_0028, // LDR r0, [pc, #40]: the registers' place
            0xe580_e03c, // STR lr, [r0, #60]
            0xe321_f000 | if i % 2 == 0 { SYS } else { USR }, // MSR
            0xe8b0_5ffe, // LDMIA r0!, {r1-r12, r14}
            0xe1b0_0000, // MOVS r0, r0
            0xe28d_d000 | i as u32 * 4, // ADD r13, r13, #n
            0xe12f_ff1e, // BX lr
        ];
        put(0x100 + i * 0x40, &program);
        put(0x100 + i * 0x40 + 0x30, &[CODE + SIZE + i as u32 * 0x40]);
    }
    let mut m = Machine::new(flash);
    let tables = [
        (0, 0x002),                              // the flash, readable only
        (4, RAM | CODE | 0xc02),
        (8, RAM | CODE | 0xc02),
        (12, (RAM + 0x8000) | 1),                // small pages
        (0x100 * 4, RAM | 0xc02),                // the RAM as it is, for the tables
    ];
    for (at, v) in tables {
        m.soc.write32(TABLE + at, v);
    }
    m.cpu.mmu_setup(TABLE, 1);
    m
}

/// Another program, its registers, and the pages.
fn prepare(m: &mut Machine, r: &mut Random, known: &[Vec<u32>; 2]) {
    let place = |r: &mut Random| r.of(&[CODE, CODE, ALIAS, PAGES]) + r.below(SIZE / 4) * 4;
    if r.below(4) == 0 {
        for at in (0..SIZE).step_by(4) {
            // Half of each kilobyte is ARM code, half Thumb.
            let v = if at & 0x200 == 0 { arm(r, &known[0]) } else { thumb(r, &known[1]) | thumb(r, &known[1]) << 16 };
            m.soc.write32(RAM + CODE + at, v);
        }
    }
    for i in 0..8 {
        for register in 0..16 {
            let mut v = place(r);
            match register {
                2..=4 | 6 => v = r.next() >> r.below(32),
                0 | 1 => v = r.below(32) * 4,
                7 | 12 | 13 => v = v & !0x200 | (v & 0x200 | v >> 9 & 1), // odd where the code is Thumb
                _ => {}
            }
            m.soc.write32(RAM + CODE + SIZE + i * 0x40 + register * 4, v);
        }
    }
    let at = RAM + 0x8000 + r.below(SIZE >> 12) * 4;
    let entry = if r.below(4) == 0 { 0 } else { page(r) };
    m.soc.write32(at, entry);
    // Which old translations would survive is not for a program to rely on.
    m.cpu.mmu_setup(TABLE, 1);
    if m.cpu.pc == bb5_core::machine::NOLO_ENTRY || r.below(8) == 0 {
        // From the beginning, by switching the MMU on; its own instruction is already translated.
        m.cpu = Cpu::default();
        m.cpu.mmu_setup(TABLE, 1);
        let start = RAM + CODE + r.below(SIZE / 4) * 4 & !0x200;
        m.soc.write32(start, 0xee01_0f10);
        m.cpu.r[0] = 0x201;
        m.cpu.pc = start;
    } else {
        let at = place(r);
        m.cpu.jump(at | (at & 0x200 != 0) as u32);
    }
}

fn state(m: &mut Machine) -> ([u32; 16], u32, u32, u32, u64, u64, u64) {
    let from = CODE as usize;
    let memory = hash(HASH_START, &m.soc.sdram[from..from + SIZE as usize]);
    (m.cpu.r, m.cpu.pc, m.cpu.cpsr(), m.cpu.spsr(), m.cpu.instructions, m.soc.cycles, memory)
}

#[test]
fn programs_end_as_they_did() {
    let known = instructions();
    let mut r = Random(0x5eed);
    let (mut whole, mut single) = (machine(), machine());
    let (mut sum, mut recorded) = (HASH_START, String::new());
    let mut stops = std::collections::BTreeMap::new();
    for round in 0..8000 {
        let mut again = Random(r.0);
        prepare(&mut whole, &mut r, &known);
        prepare(&mut single, &mut again, &known);
        let cycles = 1 + r.below(1000) as u64;
        let first = r.below(cycles as u32 + 1) as u64;
        let stop = match whole.run(first) {
            Stop::Budget => whole.run(cycles - first),
            other => other,
        };
        let mut last = Stop::Budget;
        for _ in 0..cycles {
            last = single.run(1);
            if last != Stop::Budget {
                break;
            }
        }
        let after = state(&mut whole);
        assert_eq!((stop, after), (last, state(&mut single)), "round {round}: one instruction at a time ends elsewhere");
        *stops.entry(format!("{stop:?}").split('(').next().unwrap().to_string()).or_insert(0) += 1;
        sum = after.0.iter().chain([&after.1, &after.2, &after.3]).fold(sum, |h, v| hash(h, &v.to_le_bytes()));
        sum = [after.4, after.5, after.6].iter().fold(sum, |h, v| hash(h, &v.to_le_bytes()));
        if round % 400 == 399 {
            recorded += &format!("{:>6} {sum:016x}\n", round + 1);
        }
    }
    println!("{} instructions, {} exceptions, {stops:?}", whole.soc.cycles, whole.exceptions);
    if std::env::var_os("BB5_RECORD").is_some() {
        std::fs::write(RECORDED, &recorded).unwrap();
    }
    let before = std::fs::read_to_string(RECORDED).unwrap_or_default();
    let differs = recorded.lines().zip(before.lines()).find(|(a, b)| a != b);
    assert!(recorded == before, "not as recorded, first at {differs:?}");
}

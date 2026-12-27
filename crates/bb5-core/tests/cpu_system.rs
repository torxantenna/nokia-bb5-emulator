//! Behaviour the reference vectors cannot cover: rotation, banking, exceptions, MMU.
use bb5_core::cpu::*;

struct Ram(Vec<u8>);
impl Bus for Ram {
    fn read8(&mut self, a: u32) -> u8 {
        self.0[a as usize]
    }
    fn read16(&mut self, a: u32) -> u16 {
        u16::from_le_bytes(self.0[a as usize..][..2].try_into().unwrap())
    }
    fn read32(&mut self, a: u32) -> u32 {
        u32::from_le_bytes(self.0[a as usize..][..4].try_into().unwrap())
    }
    fn write8(&mut self, a: u32, v: u8) {
        self.0[a as usize] = v;
    }
    fn write16(&mut self, a: u32, v: u16) {
        self.0[a as usize..][..2].copy_from_slice(&v.to_le_bytes());
    }
    fn write32(&mut self, a: u32, v: u32) {
        self.0[a as usize..][..4].copy_from_slice(&v.to_le_bytes());
    }
}
fn setup(code: &[u32]) -> (Cpu, Ram) {
    let mut ram = Ram(vec![0; 0x20000]);
    for (i, w) in code.iter().enumerate() {
        ram.write32(0x1000 + i as u32 * 4, *w);
    }
    let mut cpu = Cpu::default();
    cpu.pc = 0x1000;
    (cpu, ram)
}

#[test]
fn unaligned_words_rotate_on_load_and_truncate_on_store() {
    let (mut cpu, mut ram) = setup(&[0xe5912000, 0xe5813000]); // LDR r2,[r1]; STR r3,[r1]
    ram.write32(0x2000, 0x4433_2211);
    cpu.r[1] = 0x2001;
    cpu.r[3] = 0xaabb_ccdd;
    cpu.step(&mut ram);
    assert_eq!(cpu.r[2], 0x1144_3322);
    cpu.step(&mut ram);
    assert_eq!(ram.read32(0x2000), 0xaabb_ccdd);
}

#[test]
fn modes_have_their_own_registers() {
    let mut cpu = Cpu::default();
    for (i, mode) in [SVC, IRQ, FIQ, ABT, UND, SYS].into_iter().enumerate() {
        cpu.set_cpsr(mode);
        cpu.r[13] = 100 + i as u32;
        cpu.r[8] = if mode == FIQ { 7 } else { 9 };
    }
    for (mode, sp, r8) in [(SVC, 100, 9), (IRQ, 101, 9), (FIQ, 102, 7), (ABT, 103, 9), (UND, 104, 9), (USR, 105, 9)] {
        cpu.set_cpsr(mode);
        assert_eq!((cpu.r[13], cpu.r[8]), (sp, r8), "mode {mode:#x}");
    }
}

#[test]
fn swi_and_exception_return() {
    let (mut cpu, mut ram) = setup(&[0xef00_0005, 0xe3a0_0001]);
    ram.write32(8, 0xe1b0_f00e); // MOVS pc, lr
    cpu.set_cpsr(USR | 1 << 30);
    assert_eq!(cpu.step(&mut ram), Some(Exception::Swi));
    assert_eq!((cpu.mode(), cpu.pc, cpu.r[14], cpu.irq_enabled()), (SVC, 8, 0x1004, false));
    cpu.step(&mut ram);
    assert_eq!((cpu.cpsr(), cpu.pc), (USR | 1 << 30, 0x1004));
}

#[test]
fn irq_return_address() {
    let (mut cpu, mut ram) = setup(&[0xe3a0_0001, 0xe3a0_0002]);
    cpu.set_cpsr(SYS);
    cpu.step(&mut ram);
    cpu.interrupt();
    ram.write32(0x18, 0xe25e_f004); // SUBS pc, lr, #4
    cpu.step(&mut ram);
    cpu.step(&mut ram);
    assert_eq!((cpu.r[0], cpu.mode()), (2, SYS));
}

#[test]
fn mmu_translates_and_reports_faults() {
    // Table at 0x4000: VA 0 -> section 0; VA 0x100000 -> coarse table at 0x8000.
    let (mut cpu, mut ram) = setup(&[
        0xee01_0f10, // MCR p15,0,r0,c1,c0,0: MMU on
        0xe1a0_0000, 0xe1a0_0000, // two instructions the pipeline already holds
        0xe591_2000, // LDR r2,[r1]
        0xe581_2004, // STR r2,[r1,#4]: read-only for users
        0xe593_4000, // LDR r4,[r3]: unmapped
    ]);
    ram.write32(0x4000, 0xc02 | 1 << 4);
    ram.write32(0x4004, 0x8001 | 1 << 4 | 2 << 5);
    ram.write32(0x8000, 0x3000 | 0xaa0 | 2);
    ram.write32(0x3010, 0x1234);
    cpu.mmu_setup(0x4000, 0b01_0001);
    cpu.r[0] = 1;
    cpu.r[1] = 0x10_0010;
    cpu.r[3] = 0x10_1000;
    (0..3).for_each(|_| assert_eq!(cpu.step(&mut ram), None));
    cpu.set_cpsr(USR);
    assert_eq!(cpu.step(&mut ram), None);
    assert_eq!(cpu.r[2], 0x1234);
    assert_eq!(cpu.step(&mut ram), Some(Exception::DataAbort { status: 0x2f, address: 0x10_0014 }));
    assert_eq!((cpu.mode(), cpu.pc, cpu.r[14]), (ABT, 0x10, 0x1018));
    cpu.set_cpsr(USR);
    cpu.pc = 0x1014;
    assert_eq!(cpu.step(&mut ram), Some(Exception::DataAbort { status: 0x27, address: 0x10_1000 }));
}

#[test]
fn aborted_load_multiple_restores_the_base() {
    let (mut cpu, mut ram) = setup(&[0xee01_0f10, 0xe1a0_0000, 0xe1a0_0000, 0xe8b1_000c]); // MMU on; LDMIA r1!,{r2,r3}
    ram.write32(0x4000, 0xc02 | 1 << 4);
    cpu.mmu_setup(0x4000, 1);
    cpu.r[..4].copy_from_slice(&[1, 0xf_fffc, 5, 6]);
    ram.0.resize(0x10_0000, 0);
    (0..3).for_each(|_| assert_eq!(cpu.step(&mut ram), None));
    assert!(matches!(cpu.step(&mut ram), Some(Exception::DataAbort { address: 0x10_0000, .. })));
    assert_eq!(cpu.r[1..4], [0xf_fffc, 5, 6]);
}

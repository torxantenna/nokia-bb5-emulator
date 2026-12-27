//! Replays instruction vectors made by tools/gen_cpu_vectors.py. BB5_CPU_VECTORS can name a larger set.
use bb5_core::cpu::{Bus, Cpu};

const DATA: u32 = 0x20_0000;

struct Ram {
    data: [u8; 1024],
    code_at: u32,
    code: u32,
    stray: Option<u32>,
}
impl Ram {
    fn at(&mut self, pa: u32) -> usize {
        if pa.wrapping_sub(DATA) >= 1024 {
            self.stray = Some(pa);
        }
        pa as usize & 1023
    }
}
impl Bus for Ram {
    fn fetch32(&mut self, pa: u32) -> u32 {
        assert_eq!(pa, self.code_at);
        self.code
    }
    fn read8(&mut self, pa: u32) -> u8 {
        let i = self.at(pa);
        self.data[i]
    }
    fn read16(&mut self, pa: u32) -> u16 {
        self.read8(pa) as u16 | (self.read8(pa + 1) as u16) << 8
    }
    fn read32(&mut self, pa: u32) -> u32 {
        self.read16(pa) as u32 | (self.read16(pa + 2) as u32) << 16
    }
    fn write8(&mut self, pa: u32, v: u8) {
        let i = self.at(pa);
        self.data[i] = v;
    }
    fn write16(&mut self, pa: u32, v: u16) {
        v.to_le_bytes().into_iter().enumerate().for_each(|(i, b)| self.write8(pa + i as u32, b));
    }
    fn write32(&mut self, pa: u32, v: u32) {
        v.to_le_bytes().into_iter().enumerate().for_each(|(i, b)| self.write8(pa + i as u32, b));
    }
}

#[test]
fn matches_reference_model() {
    let path = std::env::var("BB5_CPU_VECTORS");
    check(&path.unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/cpu_vectors.bin").into()));
}

/// Branches, loads of the PC, status registers, swaps.
#[test]
fn flow_matches_reference_model() {
    check(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/cpu_vectors_flow.bin"));
}

fn check(path: &str) {
    let file = std::fs::read(path).unwrap();
    let mut failures = Vec::new();
    let (mut run, mut stray) = (0, 0);
    for rec in file.chunks_exact(37 * 4) {
        let w: Vec<u32> = rec.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        let (op, input, cpsr, output, flags, hash) = (w[0], &w[2..18], w[18], &w[19..35], w[35], w[36]);
        run += 1;
        let mut ram = Ram {
            data: std::array::from_fn(|i| (i * 73 + 41) as u8),
            code_at: input[15],
            code: op,
            stray: None,
        };
        let mut cpu = Cpu::default();
        cpu.set_cpsr(cpsr);
        cpu.r.copy_from_slice(input);
        cpu.pc = input[15];
        let exception = cpu.step(&mut ram);
        if ram.stray.is_some() {
            stray += 1;
            continue;
        }
        let memory = ram.data.iter().fold(0x811c_9dc5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
        let ok = memory == hash && exception.is_none() && cpu.r[..15] == output[..15] && cpu.pc == output[15] && cpu.cpsr() == flags;
        if !ok {
            failures.push(format!(
                "{} {op:08x} {exception:?}\n in  {input:x?} {cpsr:x}\n got {:x?} {:x} {:x}\n ref {output:x?} {flags:x}",
                if w[1] != 0 { "thumb" } else { "arm" }, &cpu.r[..15], cpu.pc, cpu.cpsr()
            ));
        }
    }
    if let Ok(path) = std::env::var("BB5_CPU_FAILURES") {
        std::fs::write(path, failures.join("\n")).unwrap();
    }
    println!("{run} vectors, {stray} strayed outside the data page");
    assert!(run > 1000 && stray * 20 < run);
    assert!(failures.is_empty(), "{} failures\n{}", failures.len(), failures[..failures.len().min(12)].join("\n"));
}

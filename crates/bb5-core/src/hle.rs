//! Behavioural replacements for code we do not have, and every deliberate departure from the
//! firmware's own logic. Each use is counted so reports can show what was faked.

use crate::cpu::Cpu;

/// Boot ROM image verification, called by NOLO. The ROM itself is missing.
pub const ROM_VERIFY: u32 = 0xffff_0808;

#[derive(Default, Debug)]
pub struct Hle {
    pub used: std::collections::BTreeMap<&'static str, u64>,
    pub unknown_rom_calls: std::collections::BTreeMap<u32, u64>,
}

impl Hle {
    fn note(&mut self, name: &'static str) {
        *self.used.entry(name).or_default() += 1;
    }

    /// Handle a jump into the missing boot ROM. Returns false when nothing is known about the entry.
    pub fn rom_call(&mut self, cpu: &mut Cpu) -> bool {
        match cpu.pc {
            ROM_VERIFY => {
                self.note("boot ROM: image verification reported success");
                cpu.r[0] = 1;
            }
            other => {
                *self.unknown_rom_calls.entry(other).or_default() += 1;
                return false;
            }
        }
        cpu.jump(cpu.r[14]);
        true
    }
}

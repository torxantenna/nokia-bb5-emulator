//! Behavioural replacements for code we do not have, and every deliberate departure from the
//! firmware's own logic. Each use is counted so reports can show what was faked.

use crate::cpu::{Bus, Cpu};
use crate::soc::Soc;

/// The boot ROM's one known entry. NOLO uses it to verify images; MCUSW, with the MMU on, uses it
/// to run a secure service named by a 16-byte identifier. The ROM itself is missing.
pub const ROM_ENTRY: u32 = 0xffff_0808;
/// First three words of every secure service identifier; the fourth holds the service number.
const SERVICE_ID: [u32; 3] = [0x96bd_0fab, 0x71c2_2aaf, 0xaf64_62d2];
/// Signed image check; MCUSW runs it over the DSP code before starting the DSP.
const SERVICE_VERIFY_IMAGE: u32 = 0x14;
const SUCCESS: u32 = 1;
const FAILURE: u32 = 0;

#[derive(Default, Debug)]
pub struct Hle {
    pub used: std::collections::BTreeMap<&'static str, u64>,
    pub unknown_rom_calls: std::collections::BTreeMap<u32, u64>,
    /// Secure services requested, by number: calls and the last caller.
    pub services: std::collections::BTreeMap<u32, (u64, u32)>,
}

impl Hle {
    fn note(&mut self, name: &'static str) {
        *self.used.entry(name).or_default() += 1;
    }

    /// Handle a jump into the missing boot ROM. Returns false when nothing is known about the entry.
    pub fn rom_call(&mut self, cpu: &mut Cpu, soc: &mut Soc) -> bool {
        if cpu.pc != ROM_ENTRY {
            *self.unknown_rom_calls.entry(cpu.pc).or_default() += 1;
            return false;
        }
        let id: [u32; 4] = std::array::from_fn(|i| soc.fetch32(cpu.r[0] + 4 * i as u32));
        cpu.r[0] = if !cpu.mmu.enabled() {
            self.note("boot ROM: image verification reported success");
            SUCCESS
        } else if id[..3] == SERVICE_ID {
            self.service(id[3] >> 16, cpu.r[14])
        } else {
            return false;
        };
        cpu.jump(cpu.r[14]);
        true
    }

    /// Services we cannot reproduce report failure; the firmware has a path for that.
    fn service(&mut self, number: u32, caller: u32) -> u32 {
        let entry = self.services.entry(number).or_default();
        *entry = (entry.0 + 1, caller);
        if number == SERVICE_VERIFY_IMAGE {
            self.note("boot ROM: signed image check reported success");
            return SUCCESS;
        }
        FAILURE
    }
}

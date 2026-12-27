//! CP15 state and address translation. The TLB works in 1 KB steps so subpage permissions and tiny
//! pages need no special cases.

use crate::state::{Error, State};
use super::Bus;

const ENTRIES: usize = 4096;
const M: u32 = 1;
const A: u32 = 1 << 1;
const S: u32 = 1 << 8;
const R: u32 = 1 << 9;
const V: u32 = 1 << 13;

#[derive(Clone, Copy)]
struct Entry {
    /// Virtual page, with the generation it was cached in above it.
    page: u32,
    /// Physical address; below it the domain in bits 7-4, and what a client of it may do in bits 3-0:
    /// privileged read, privileged write, user read, user write.
    base: u32,
}
/// Generations fit above the 22 bits of a page number; `EMPTY` uses the last one.
const GENERATION: u32 = 1 << 22;
const LAST_GENERATION: u32 = u32::MAX - (GENERATION - 1);
const EMPTY: Entry = Entry { page: u32::MAX, base: 0 };

/// Code, stack and data lie at the same places in different megabytes; keep them apart.
#[inline(always)]
fn place(va: u32) -> usize {
    ((va >> 10 ^ va >> 21) as usize) % ENTRIES
}

#[derive(Clone)]
pub struct Mmu {
    control: u32,
    table: u32,
    domains: u32,
    data_status: u32,
    prefetch_status: u32,
    fault_address: u32,
    process: u32,
    context: u32,
    lockdown: [u32; 4],
    tcm: [u32; 2],
    tlb: Box<[Entry]>,
    /// The sections, by megabyte. `tlb` holds parts of them.
    sections: Box<[Entry]>,
    /// Where `tlb` may hold parts of 64 KB pages: a bit for each, by the lowest bits of their numbers.
    large: u64,
    /// The domains whose permissions count, one bit each.
    clients: u32,
    generation: u32,
    fetch_page: [Entry; 2],
    /// Instructions already in the pipeline when the MMU was switched on; they keep their old address.
    prefetched: u8,
}

impl Default for Mmu {
    fn default() -> Self {
        Mmu {
            control: 0x0005_0078,
            table: 0,
            domains: 0,
            data_status: 0,
            prefetch_status: 0,
            fault_address: 0,
            process: 0,
            context: 0,
            lockdown: [0; 4],
            tcm: [0; 2],
            tlb: vec![EMPTY; ENTRIES].into(),
            sections: vec![EMPTY; 4096].into(),
            large: 0,
            clients: 0,
            generation: 0,
            fetch_page: [EMPTY; 2],
            prefetched: 0,
        }
    }
}

enum Fault {
    Translation,
    Domain,
    Permission,
}

impl Mmu {
    pub fn high_vectors(&self) -> bool {
        self.control & V != 0
    }
    pub fn alignment_checked(&self) -> bool {
        self.control & A != 0
    }
    pub fn enabled(&self) -> bool {
        self.control & M != 0
    }
    pub fn table(&self) -> u32 {
        self.table
    }
    pub(super) fn set_prefetch_fault(&mut self, status: u32) {
        self.prefetch_status = status;
    }
    pub(super) fn set_data_fault(&mut self, status: u32, address: u32) {
        self.data_status = status;
        self.fault_address = address;
    }

    /// The firmware does this thousands of times a second, so old entries are only cleared when the
    /// generations run out.
    fn flush(&mut self) {
        self.generation += GENERATION;
        if self.generation == LAST_GENERATION {
            self.generation = 0;
            self.tlb.fill(EMPTY);
            self.sections.fill(EMPTY);
        }
        self.large = 0;
        self.fetch_page = [EMPTY; 2];
    }

    /// Forget one page. The firmware does this even more often, as it moves pages about.
    fn forget(&mut self, va: u32) {
        self.fetch_page = [EMPTY; 2];
        let va = self.modified(va);
        if self.sections[(va >> 20) as usize].page == va >> 20 | self.generation {
            return self.flush();
        }
        let size = if self.large >> (va >> 16 & 63) & 1 != 0 { 1 << 16 } else { 1 << 12 };
        for at in (0..size).step_by(1 << 10).map(|i| va & !(size - 1) | i) {
            let e = &mut self.tlb[place(at)];
            if e.page == at >> 10 | self.generation {
                *e = EMPTY;
            }
        }
    }

    fn set_domains(&mut self, v: u32) {
        self.domains = v;
        self.clients = (0..16).filter(|d| v >> (2 * d) & 3 == 1).fold(0, |all, d| all | 1 << d);
        self.fetch_page = [EMPTY; 2];
    }

    /// Low addresses belong to the running process.
    #[inline(always)]
    fn modified(&self, va: u32) -> u32 {
        if va < 32 << 20 { va | self.process } else { va }
    }

    /// Instructions are still to come from where the MMU was off.
    #[inline(always)]
    pub fn piped(&self) -> bool {
        self.prefetched > 0
    }

    #[inline]
    pub(super) fn fetch<B: Bus>(&mut self, bus: &mut B, va: u32, privileged: bool) -> Result<u32, u32> {
        let slot = privileged as usize;
        let hit = self.fetch_page[slot];
        if hit.page == va >> 10 {
            return Ok(hit.base | va & 0x3ff);
        }
        if self.prefetched > 0 {
            self.prefetched -= 1;
            return Ok(va);
        }
        let base = self.translate(bus, va & !0x3ff, false, privileged)?;
        self.fetch_page[slot] = Entry { page: va >> 10, base };
        Ok(base | va & 0x3ff)
    }

    /// The physical address, or the fault status.
    #[inline(always)]
    pub(super) fn translate<B: Bus>(&mut self, bus: &mut B, va: u32, write: bool, privileged: bool) -> Result<u32, u32> {
        if self.control & M == 0 {
            return Ok(va);
        }
        let va = self.modified(va);
        let need = 1 << (write as u32 + 2 * !privileged as u32);
        let e = self.tlb[place(va)];
        if e.page == va >> 10 | self.generation && e.base & need != 0 && self.clients >> (e.base >> 4 & 15) & 1 != 0 {
            return Ok(e.base & !0x3ff | va & 0x3ff);
        }
        self.look_up(bus, va, need)
    }

    #[inline(never)]
    fn look_up<B: Bus>(&mut self, bus: &mut B, va: u32, need: u32) -> Result<u32, u32> {
        let known = |e: Entry, page: u32, domains: u32| {
            e.page == page && match domains >> (2 * (e.base >> 4 & 15)) & 3 {
                1 => e.base & need != 0,
                3 => true,
                _ => false,
            }
        };
        let at = place(va);
        let page = va >> 10 | self.generation;
        if known(self.tlb[at], page, self.domains) {
            return Ok(self.tlb[at].base & !0x3ff | va & 0x3ff);
        }
        let section = self.sections[(va >> 20) as usize];
        let base = if known(section, va >> 20 | self.generation, self.domains) {
            section.base | va & 0x000f_fc00
        } else {
            self.walk(bus, va, need)?
        };
        self.tlb[at] = Entry { page, base };
        Ok(base & !0x3ff | va & 0x3ff)
    }

    /// Reads the tables. Returns the address as in `Entry`.
    fn walk<B: Bus>(&mut self, bus: &mut B, va: u32, need: u32) -> Result<u32, u32> {
        let first = bus.fetch32(self.table & !0x3fff | va >> 20 << 2);
        let domain = first >> 5 & 15;
        let section = first & 3 == 2;
        let status = |fault: Fault| {
            let code = match fault {
                Fault::Translation => 5,
                Fault::Domain => 9,
                Fault::Permission => 13,
            };
            code | if section { 0 } else { 2 } | domain << 4
        };
        let (base, ap) = match first & 3 {
            0 => return Err(5),
            2 => (first & 0xfff0_0000 | va & 0x000f_fc00, first >> 10 & 3),
            kind => {
                let second = bus.fetch32(if kind == 1 {
                    first & !0x3ff | (va >> 12 & 0xff) << 2
                } else {
                    first & !0xfff | (va >> 10 & 0x3ff) << 2
                });
                match second & 3 {
                    0 => return Err(status(Fault::Translation)),
                    1 => {
                        self.large |= 1 << (va >> 16 & 63);
                        (second & 0xffff_0000 | va & 0xfc00, second >> (4 + 2 * (va >> 14 & 3)) & 3)
                    }
                    2 => (second & 0xffff_f000 | va & 0x0c00, second >> (4 + 2 * (va >> 10 & 3)) & 3),
                    _ => (second & 0xffff_fc00, second >> 4 & 3),
                }
            }
        };
        let allow = match (ap, self.control & (S | R)) {
            (0, S) => 0b0001,
            (0, R) => 0b0101,
            (0, _) => 0,
            (1, _) => 0b0011,
            (2, _) => 0b0111,
            _ => 0b1111,
        };
        match self.domains >> (domain * 2) & 3 {
            1 if allow & need == 0 => return Err(status(Fault::Permission)),
            1 | 3 => {}
            _ => return Err(status(Fault::Domain)),
        }
        let base = base | domain << 4 | allow;
        if section {
            self.sections[(va >> 20) as usize] = Entry { page: va >> 20 | self.generation, base: base & !0x000f_fc00 };
        }
        Ok(base)
    }

    /// MRC p15. `None` is an undefined instruction.
    pub(super) fn read(&self, crn: u32, op1: u32, crm: u32, op2: u32) -> Option<u32> {
        Some(match (crn, op1, crm, op2) {
            (0, 0, _, 1) => 0x1d15_2152,
            (0, 0, _, 2) => 0,
            (0, 0, _, _) => 0x4106_9265,
            (1, 0, _, _) => self.control,
            (2, 0, _, _) => self.table,
            (3, 0, _, _) => self.domains,
            (5, 0, _, 0) => self.data_status,
            (5, 0, _, _) => self.prefetch_status,
            (6, 0, _, _) => self.fault_address,
            // Test-and-clean: Z set means the data cache is clean.
            (7, 0, 10 | 14, 3) => 1 << 30,
            (7, 0, _, _) => 0,
            (9, 0, 0, _) => self.lockdown[(op2 & 1) as usize],
            (9, 0, 1, _) => self.tcm[(op2 & 1) as usize],
            (10, 0, _, _) => self.lockdown[2],
            (13, 0, _, 0) => self.process,
            (13, 0, _, _) => self.context,
            (15, _, _, _) => 0,
            _ => return None,
        })
    }

    /// MCR p15. Returns `Some(true)` when the write is wait-for-interrupt.
    pub(super) fn write(&mut self, crn: u32, op1: u32, crm: u32, op2: u32, v: u32) -> Option<bool> {
        match (crn, op1, crm, op2) {
            (1, 0, _, _) => {
                self.prefetched = if v & !self.control & M != 0 { 2 } else { 0 };
                self.control = v & 0xf3ff | 0x0005_0078;
                self.flush();
            }
            (2, 0, _, _) => {
                self.table = v;
                self.flush();
            }
            (3, 0, _, _) => self.set_domains(v),
            (5, 0, _, 0) => self.data_status = v,
            (5, 0, _, _) => self.prefetch_status = v,
            (6, 0, _, _) => self.fault_address = v,
            (7, 0, 0, 4) => return Some(true),
            (7, 0, _, _) => {}
            (8, 0, _, 1) => self.forget(v),
            (8, 0, _, _) => self.flush(),
            (9, 0, 0, _) => self.lockdown[(op2 & 1) as usize] = v,
            (9, 0, 1, _) => self.tcm[(op2 & 1) as usize] = v,
            (10, 0, _, _) => self.lockdown[2] = v,
            (13, 0, _, 0) => {
                self.process = v & 0xfe00_0000;
                self.flush();
            }
            (13, 0, _, _) => self.context = v,
            (15, _, _, _) => {}
            _ => return None,
        }
        Some(false)
    }
}

// Cached translations are not saved; `flush` drops the ones there are.
impl State for Mmu {
    fn save(&self, out: &mut Vec<u8>) {
        let Mmu { control, table, domains, data_status, prefetch_status, fault_address, process, context, .. } = self;
        [*control, *table, *domains, *data_status, *prefetch_status, *fault_address, *process, *context].save(out);
        self.lockdown.save(out);
        self.tcm.save(out);
        self.prefetched.save(out);
    }
    fn load(&mut self, from: &mut &[u8]) -> Result<(), Error> {
        let Mmu { control, table, domains, data_status, prefetch_status, fault_address, process, context, .. } = self;
        for r in [control, table, domains, data_status, prefetch_status, fault_address, process, context] {
            r.load(from)?;
        }
        self.lockdown.load(from)?;
        self.tcm.load(from)?;
        self.prefetched.load(from)?;
        self.set_domains(self.domains);
        self.flush();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Table(u32);
    impl Bus for Table {
        fn fetch32(&mut self, _: u32) -> u32 {
            self.0 | 0xc02
        }
        fn read8(&mut self, _: u32) -> u8 {
            0
        }
        fn read16(&mut self, _: u32) -> u16 {
            0
        }
        fn read32(&mut self, _: u32) -> u32 {
            0
        }
        fn write8(&mut self, _: u32, _: u8) {}
        fn write16(&mut self, _: u32, _: u16) {}
        fn write32(&mut self, _: u32, _: u32) {}
    }

    #[test]
    fn a_flush_forgets_every_time() {
        let mut m = Mmu { control: M, domains: 1, clients: 1, ..Mmu::default() };
        for i in 0..3000u32 {
            let mut bus = Table((i & 0xff) << 20);
            assert_eq!(m.translate(&mut bus, 0x1234_5678, false, true).ok(), Some((i & 0xff) << 20 | 0x4_5678));
            // Still cached: the new table is not looked at.
            assert_eq!(m.translate(&mut Table(0xfff << 20), 0x1234_5678, false, true).ok(), Some((i & 0xff) << 20 | 0x4_5678));
            m.write(8, 0, 7, 0, 0);
        }
    }
}

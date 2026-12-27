use crate::cpu::{Bus, Cpu, Exception};
use crate::hle::{Hle, ROM_ENTRY};
use crate::soc::{Code, Soc};
use crate::state::{self, State};

/// Why `run` returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The instruction budget ran out.
    Budget,
    Breakpoint(u32),
    /// A branch-to-self with interrupts masked: the firmware gave up.
    Hang(u32),
    /// A jump into boot ROM code we know nothing about.
    UnknownRom(u32),
    /// The same exception address faulted repeatedly.
    ExceptionLoop(u32),
    /// The firmware switched the phone off; `power_on` starts it again.
    PowerOff,
}

const HISTORY: usize = 64;

pub struct Machine {
    pub cpu: Cpu,
    pub soc: Soc,
    pub hle: Hle,
    pub breakpoints: Vec<u32>,
    /// Functions whose calls and results go to standard error.
    pub calls: Vec<u32>,
    /// Also log every call into this range of addresses.
    pub call_range: Option<(u32, u32)>,
    /// Also show the memory their pointer arguments refer to.
    pub call_memory: bool,
    /// Physical RAM words whose changes go to standard error, with their last value.
    pub watches: Vec<(u32, u32)>,
    /// Pending returns: return address, stack pointer, function.
    returns: Vec<(u32, u32, u32)>,
    /// Ring of recent branch targets.
    history: [(u32, u32); HISTORY],
    history_at: usize,
    pub exceptions: u64,
    pub log_exceptions: bool,
}

/// NOLO's first instruction. The boot ROM would normally find it through the flash tables.
pub const NOLO_ENTRY: u32 = 0x4_0700;

impl Machine {
    /// A powered-on phone, at the point where the boot ROM hands over to NOLO.
    pub fn new(flash: Vec<u8>) -> Self {
        let mut cpu = Cpu::default();
        cpu.pc = NOLO_ENTRY;
        Machine {
            cpu,
            soc: Soc::new(flash),
            hle: Hle::default(),
            breakpoints: Vec::new(),
            calls: Vec::new(),
            call_range: None,
            call_memory: false,
            watches: Vec::new(),
            returns: Vec::new(),
            history: [(0, 0); HISTORY],
            history_at: 0,
            exceptions: 0,
            log_exceptions: false,
        }
    }

    /// Give a new phone the date and time, as though its clock had been set and kept running:
    /// `local` counts seconds from 1970-01-01 in local time. Only before the phone first starts; returns
    /// false, changing nothing, if its permanent memory already holds anything.
    pub fn set_clock(&mut self, local: i64) -> bool {
        if !crate::pm::set_clock(&mut self.soc.nor.bytes, local) {
            return false;
        }
        self.soc.nor.dirty.extend(crate::pm::changed_blocks());
        self.soc.cbus.keep_clock(local.rem_euclid(86_400) as u32);
        true
    }

    /// The whole phone, to continue from later.
    pub fn save(&self) -> Vec<u8> {
        let mut plain = Vec::new();
        self.soc.save(&mut plain);
        self.cpu.save(&mut plain);
        self.cards().save(&mut plain);
        state::pack(&plain)
    }

    /// Stands for what the phone is and shows, to tell whether two runs went the same way. It leaves out
    /// how `save` writes things down, which may change between versions.
    pub fn fingerprint(&self) -> u64 {
        let mut cpu = Vec::new();
        self.cpu.save(&mut cpu);
        cpu.extend(self.soc.cycles.to_le_bytes());
        let memory = [&cpu, &self.soc.sdram, &self.soc.iram, &self.soc.nor.bytes];
        let sum = memory.into_iter().fold(state::HASH_START, |h, bytes| state::hash(h, bytes));
        let pixels = self.soc.lcd.panels.iter().flat_map(|p| &p.pixels);
        pixels.fold(sum, |h, p| state::hash(h, &p.to_le_bytes()))
    }

    /// Stand for the contents of the memory card and the SIM, zero for none. The phone remembers much
    /// of them, so a saved phone can only go on with the same ones as they were.
    pub fn cards(&self) -> [u64; 2] {
        let sim = self.soc.simif.sim.as_ref().map_or(0, |s| s.fingerprint());
        [self.soc.mmc.card.as_ref().map_or(0, |c| c.fingerprint()), sim]
    }

    /// Continue from a saved state. The phone must be new, with the same firmware; after an error it
    /// is no longer usable. Returns what `cards` was then; the cards themselves are not in the saved state.
    pub fn load(&mut self, saved: &[u8]) -> Result<[u64; 2], state::Error> {
        let plain = state::unpack(saved)?;
        let from = &mut &plain[..];
        self.soc.load(from)?;
        self.cpu.load(from)?;
        let mut cards = [0; 2];
        cards.load(from)?;
        if from.is_empty() { Ok(cards) } else { Err(state::Error::Damaged) }
    }

    /// What the phone has stored in its flash, without the running program.
    pub fn save_flash(&self) -> Vec<u8> {
        let mut plain = Vec::new();
        self.soc.nor.save(&mut plain);
        state::pack(&plain)
    }

    /// Give a new phone the flash contents of an earlier one: from `save_flash`, or from `save` of
    /// this or an earlier version of the emulator.
    pub fn load_flash(&mut self, saved: &[u8]) -> Result<(), state::Error> {
        self.soc.nor.load(&mut &state::unpack_flash(saved)?[..])?;
        self.soc.nor.reset();
        self.soc.nor.dirty.extend(crate::pm::calibrate(&mut self.soc.nor.bytes));
        Ok(())
    }

    /// Switch the phone on again. Hold the power key for about a second, as with a new phone.
    pub fn power_on(&mut self) {
        self.restart(false);
    }

    fn restart(&mut self, keep_ram: bool) {
        self.soc.restart(keep_ram);
        let instructions = self.cpu.instructions;
        self.cpu = Cpu::default();
        self.cpu.pc = NOLO_ENTRY;
        self.cpu.instructions = instructions;
        self.returns.clear();
    }

    /// Run for a span of virtual time; an instruction takes one cycle.
    pub fn run(&mut self, cycles: u64) -> Stop {
        let end = self.soc.cycles + cycles;
        while self.soc.cycles < end {
            if self.soc.cycles >= self.soc.next_event {
                if self.soc.cbus.off {
                    self.soc.lcd = Default::default();
                    self.soc.cycles = end;
                    return Stop::PowerOff;
                }
                if self.soc.resetting {
                    self.restart(true);
                }
                self.soc.tick();
            }
            let [irq, fiq] = self.soc.intc.lines;
            if irq || fiq {
                self.cpu.halted = false;
                if fiq && self.cpu.fiq_enabled() {
                    self.cpu.fast_interrupt();
                } else if irq && self.cpu.irq_enabled() {
                    self.cpu.interrupt();
                }
            }
            if self.cpu.halted {
                self.soc.cycles = self.soc.next_event.min(end);
                continue;
            }
            let at = self.cpu.pc;
            let in_rom = at == ROM_ENTRY || at >= 0xffff_0000 && !self.cpu.mmu.enabled();
            if in_rom && !self.hle.rom_call(&mut self.cpu, &mut self.soc) {
                return Stop::UnknownRom(at);
            }
            let stop = if self.watched() { self.step() } else { self.burst(end) };
            if let Some(stop) = stop {
                return stop;
            }
        }
        Stop::Budget
    }

    /// Instructions up to something that needs a look: time for a device, an access to one, or a change in
    /// the processor's mode or mappings.
    fn burst(&mut self, end: u64) -> Option<Stop> {
        self.soc.limit = self.soc.next_event.min(end);
        self.cpu.changed = false;
        if self.cpu.mmu.piped() {
            return self.step();
        }
        let start = self.soc.cycles;
        let mut page = u32::MAX;
        let mut code: *const Code = std::ptr::null();
        let stop = loop {
            if self.soc.cycles >= self.soc.limit || self.cpu.changed {
                break None;
            }
            let at = self.cpu.pc;
            if at >> 10 != page {
                match self.cpu.code(&mut self.soc, at & !0x3ff).ok().and_then(|pa| self.soc.code(pa)) {
                    Some(found) => (page, code) = (at >> 10, found),
                    // Nothing to read there.
                    None => {
                        self.cpu.instructions += self.soc.cycles - start;
                        return self.step();
                    }
                }
            }
            // SAFETY: `code` points into the flash or RAM since `page` was set to a real page. Those buffers
            // stay where they are while instructions run; the one device that exchanges two of them, the
            // memory controller, ends this loop as any access to a device does, before the next turn. Nothing
            // borrows them between instructions.
            let code = unsafe { &*code };
            let op = if self.cpu.thumb { code.half(at) } else { code.word(at) };
            self.soc.pc = at;
            let raised = self.cpu.execute(&mut self.soc, op);
            self.soc.cycles += 1;
            let next = self.cpu.pc;
            if next.wrapping_sub(at) > 4 || raised {
                if let Some(stop) = self.jumped(at, next, raised) {
                    break Some(stop);
                }
            }
        };
        self.cpu.instructions += self.soc.cycles - start;
        self.cpu.at = self.soc.pc;
        stop
    }

    /// Something other than the next instruction follows; perhaps because of an exception.
    #[inline(always)]
    fn jumped(&mut self, at: u32, next: u32, raised: bool) -> Option<Stop> {
        self.history[self.history_at % HISTORY] = (at, next);
        self.history_at += 1;
        // Jumps into the boot ROM are looked at in `run`.
        self.cpu.changed |= next >= 0xffff_0000;
        if raised {
            if let Some(stop) = self.excepted(at) {
                return Some(stop);
            }
        }
        (next == at && !self.cpu.irq_enabled()).then_some(Stop::Hang(at))
    }

    #[cold]
    fn excepted(&mut self, at: u32) -> Option<Stop> {
        self.exceptions += 1;
        // The vector itself faulting means nothing can recover.
        if at < 0x20 || (0xffff_0000..0xffff_0020).contains(&at) {
            return Some(Stop::ExceptionLoop(at));
        }
        if let Some((e, _)) = self.cpu.last_exception.filter(|(e, _)| self.log_exceptions && *e != Exception::Swi) {
            eprintln!("  {at:08x}: {e:x?} lr={:08x}", self.cpu.r[14]);
        }
        None
    }

    /// Whether someone wants to see every instruction.
    fn watched(&self) -> bool {
        !self.watches.is_empty() || !self.calls.is_empty() || self.call_range.is_some() || !self.breakpoints.is_empty()
    }

    /// One instruction, in the plain way.
    fn step(&mut self) -> Option<Stop> {
        let at = self.cpu.pc;
        self.soc.pc = at;
        let raised = self.cpu.step(&mut self.soc).is_some();
        self.soc.cycles += 1;
        let next = self.cpu.pc;
        if next.wrapping_sub(at) > 4 || raised {
            if let Some(stop) = self.jumped(at, next, raised) {
                return Some(stop);
            }
        }
        for (address, last) in &mut self.watches {
            let v = self.soc.fetch32(*address);
            if v != *last {
                let seconds = self.soc.cycles as f64 / crate::soc::timer::CPU_HZ as f64;
                eprintln!("  {seconds:8.3} s [{address:08x}] {last:08x} -> {v:08x} at {at:08x}, lr {:08x}", self.cpu.r[14]);
                *last = v;
            }
        }
        if !self.calls.is_empty() || self.call_range.is_some() {
            self.log_call(at, next);
        }
        self.breakpoints.contains(&next).then_some(Stop::Breakpoint(next))
    }

    fn log_call(&mut self, at: u32, next: u32) {
        let r = self.cpu.r;
        let seconds = self.soc.cycles as f64 / crate::soc::timer::CPU_HZ as f64;
        if let Some(i) = self.returns.iter().position(|&(at, sp, _)| at == next && sp == r[13]) {
            let (_, _, function) = self.returns.remove(i);
            eprintln!("  {seconds:8.3} s {function:08x} returned {:x}", r[0]);
        }
        // A call sets the link register to the instruction after it.
        let called = |(low, high): (u32, u32)| (low..high).contains(&next) && [at + 2, at + 4].contains(&(r[14] & !1));
        if self.calls.contains(&next) || self.call_range.is_some_and(called) {
            eprintln!("  {seconds:8.3} s {next:08x}({:x}, {:x}, {:x}, {:x}) from {:08x}", r[0], r[1], r[2], r[3], r[14] & !1);
            let arguments = if self.call_memory { [r[0], r[1], r[2], r[3]] } else { [0; 4] };
            for (i, at) in arguments.into_iter().enumerate() {
                // RAM only: peeking at a device could change its state.
                if at >> 24 == 0xd8 {
                    let words = (0..8).map_while(|w| self.cpu.peek32(&mut self.soc, (at & !3) + w * 4));
                    let bytes: Vec<String> = words.flat_map(u32::to_le_bytes).map(|b| format!("{b:02x}")).collect();
                    eprintln!("               r{i}: {}", bytes.join(" "));
                }
            }
            if self.call_memory {
                eprintln!("               callers: {}", self.callers().join(" "));
            }
            self.returns.push((r[14] & !1, r[13], next));
        }
    }

    /// Return addresses found on the stack: values that point just after a call. The firmware keeps no
    /// frame pointers, so stale entries are possible.
    pub fn callers(&mut self) -> Vec<String> {
        let (sp, mut found) = (self.cpu.r[13], vec![format!("{:x}", self.cpu.r[14] & !1)]);
        for i in 0..256 {
            let Some(v) = self.cpu.peek32(&mut self.soc, sp + 4 * i) else { break };
            if v >> 24 != 0xf0 && v >> 24 != 0xf1 && v >> 24 != 0xfe {
                continue;
            }
            let call = if v & 1 != 0 {
                let at = v & !1;
                let half = |m: &mut Machine, a: u32| m.cpu.peek32(&mut m.soc, a & !3).map_or(0, |w| w >> ((a & 2) * 8) & 0xffff);
                let (first, second) = (half(self, at - 4), half(self, at - 2));
                first >> 11 == 0x1e && matches!(second >> 11, 0x1d | 0x1f) || second & 0xff87 == 0x4780
            } else {
                v & 3 == 0 && self.cpu.peek32(&mut self.soc, v - 4).is_some_and(|w| w >> 24 & 0xf == 0xb || w >> 25 == 0x7d)
            };
            if call {
                found.push(format!("{:x}", v & !1));
            }
        }
        found
    }

    /// Recent taken branches, oldest first.
    pub fn branches(&self) -> Vec<(u32, u32)> {
        let from = self.history_at.saturating_sub(HISTORY);
        (from..self.history_at).map(|i| self.history[i % HISTORY]).collect()
    }
}

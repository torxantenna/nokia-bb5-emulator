//! Interrupt controller at 0x40000000.
//!
//! Three blocks: IRQ (+0x00), FIQ (+0x40) and the two master gates (+0x80). Reading +8 of the IRQ
//! or FIQ block returns the next pending source and acknowledges it, or all ones when none is left;
//! the firmware's dispatch loops rely on both. With the master gate closed, reading only looks: the
//! flash driver polls it that way during an erase, to let interrupts in, and must not lose them.
//! (That the gate makes the difference is inferred.)

/// The firmware rejects source numbers from here up.
pub const SOURCES: usize = 0xe2;
const NONE: u32 = u32::MAX;
/// Per-source configuration bit that routes it to FIQ (IRQ sources use 2, FIQ sources 6).
const ROUTE_FIQ: u32 = 4;

pub struct Intc {
    pending: [bool; SOURCES],
    /// Sources held active by a device until it is serviced.
    level: [bool; SOURCES],
    enabled: [bool; SOURCES],
    config: [u32; SOURCES],
    selected: usize,
    /// Nested disable counts for IRQ and FIQ. Counting rather than a flag is inferred: the
    /// firmware nests its critical sections and never saves the previous state.
    gate: [u32; 2],
    /// Request lines to the CPU, IRQ then FIQ.
    pub lines: [bool; 2],
    /// Deliveries per source, for reports.
    pub taken: [u64; SOURCES],
}

impl Default for Intc {
    fn default() -> Self {
        Intc {
            pending: [false; SOURCES],
            level: [false; SOURCES],
            enabled: [false; SOURCES],
            config: [0; SOURCES],
            selected: 0,
            gate: [0; 2],
            lines: [false; 2],
            taken: [0; SOURCES],
        }
    }
}

impl Intc {
    fn next(&self, fiq: bool) -> Option<usize> {
        (0..SOURCES).find(|&i| {
            self.enabled[i] && (self.pending[i] || self.level[i]) && (self.config[i] & ROUTE_FIQ != 0) == fiq
        })
    }

    fn update(&mut self) {
        self.lines = [
            self.gate[0] == 0 && self.next(false).is_some(),
            self.gate[1] == 0 && self.next(true).is_some(),
        ];
    }

    /// Latch an event.
    pub fn raise(&mut self, source: usize) {
        self.pending[source] = true;
        self.update();
    }

    /// Drop a latched event.
    pub fn withdraw(&mut self, source: usize) {
        self.pending[source] = false;
        self.update();
    }

    /// Follow a device's interrupt output.
    pub fn set_level(&mut self, source: usize, active: bool) {
        if self.level[source] != active {
            self.level[source] = active;
            self.update();
        }
    }

    pub fn read(&mut self, offset: u32) -> Option<u32> {
        Some(match offset {
            0x08 | 0x48 => match self.next(offset == 0x48) {
                Some(i) if self.gate[(offset == 0x48) as usize] != 0 => i as u32,
                Some(i) => {
                    self.pending[i] = false;
                    self.taken[i] += 1;
                    self.update();
                    i as u32
                }
                None => NONE,
            },
            0x24 | 0x64 => self.config[self.selected],
            0x90 => self.gate[0],
            0x58 | 0x9c => self.gate[1],
            _ => return None,
        })
    }

    pub fn write(&mut self, offset: u32, v: u32) -> bool {
        let source = v as usize;
        match offset {
            0x0c if source < SOURCES => self.enabled[source] = true,
            0x10 if v == NONE => self.enabled = [false; SOURCES],
            0x10 if source < SOURCES => self.enabled[source] = false,
            0x20 | 0x60 if source < SOURCES => self.selected = source,
            0x24 | 0x64 => self.config[self.selected] = v,
            0x88 => self.gate[0] += 1,
            0x8c => self.gate[0] = self.gate[0].saturating_sub(1),
            0x90 => self.gate[0] = v,
            0x94 => self.gate[1] += 1,
            0x98 => self.gate[1] = self.gate[1].saturating_sub(1),
            0x9c => self.gate[1] = v,
            _ => return false,
        }
        self.update();
        true
    }

    /// Sources that are waiting but not enabled, for reports.
    pub fn blocked(&self) -> Vec<usize> {
        (0..SOURCES).filter(|&i| (self.pending[i] || self.level[i]) && !self.enabled[i]).collect()
    }
    pub fn enabled(&self) -> Vec<usize> {
        (0..SOURCES).filter(|&i| self.enabled[i]).collect()
    }
}

crate::state::state!(Intc { pending, level, enabled, config, selected, gate, lines } skip { taken });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_with_the_gate_closed_keeps_the_event() {
        let mut c = Intc::default();
        c.write(0x0c, 0x24);
        c.write(0x88, 1);
        c.raise(0x24);
        assert_eq!((c.read(8), c.lines[0]), (Some(0x24), false));
        c.write(0x8c, 1);
        assert!(c.lines[0]);
        assert_eq!((c.read(8), c.read(8)), (Some(0x24), Some(NONE)));
    }

    #[test]
    fn withdrawn_event_does_not_fire_when_enabled() {
        let mut c = Intc::default();
        c.raise(0x24);
        c.withdraw(0x24);
        c.write(0x0c, 0x24);
        assert!(!c.lines[0]);
        c.raise(0x24);
        assert!(c.lines[0]);
    }
}

//! CBUS controller (0x2003_0700) with the AVILMA and BETTY power-management chips behind it.

use super::timer::{CPU_HZ, SLEEP_HZ};

pub const AVILMA: usize = 1;
pub const BETTY: usize = 2;
/// Interrupt status, the same number in both chips, and each chip's mask register.
const IRQ_STATUS: usize = 1;
const IRQ_MASK: [(usize, usize); 2] = [(AVILMA, 2), (BETTY, 3)];
/// BETTY battery current measurement: start bit in `CURRENT_CONTROL`, length in `CURRENT_TIMER`.
const CURRENT_CONTROL: usize = 0x08;
const CURRENT_START: u16 = 1 << 6;
const CURRENT_TIMER: usize = 0x0c;
const CURRENT_IRQ: u16 = 1 << 7;
/// Length of one timer unit. Assumed: the firmware's self-test allows 313 ms for one.
const CURRENT_UNIT: u64 = CPU_HZ / 4;
/// AVILMA SIM card interface: control register, and its timer (32,768 Hz, inferred from the
/// firmware loading 65,530 for 2 s). The driver uses the timer to give up on a silent card.
const SIM_CONTROL: usize = 0x1c;
const SIM_TIMER_START: u16 = 1 << 3;
const SIM_TIMER: usize = 0x1d;
const SIM_TIMER_IRQ: u16 = 1 << 10;
const ADC: usize = 0x08;
const STATUS: usize = 0x16;
const BATTERY_PRESENT: u16 = 1 << 8;
/// SIM slot closed. High even with no card fitted (inferred: with it low the firmware runs the SIM
/// timer without a handler and resets), so it probably follows the battery that covers the slot.
const SIM_SLOT_CLOSED: u16 = 1 << 13;
/// High while the power key is up. A press also raises interrupt 15 (bit 0).
const POWER_KEY_UP: u16 = 1 << 5;
const POWER_KEY_IRQ: u16 = 1;
const ADC_BATTERY: usize = 8;
const ADC_BSI: usize = 1;

#[derive(Clone)]
pub struct Cbus {
    data: u32,
    /// 10-bit results by ADC channel.
    pub adc: [u16; 16],
    registers: [u32; 0x40],
    /// Chip registers, indexed by slave address and register number.
    pub chip: [[u16; 32]; 8],
    /// Cycle at which the current measurement ends.
    current_due: Option<u64>,
    /// Cycle at which the SIM timer runs out.
    sim_due: Option<u64>,
    /// The SIM timer has been loaded since it last started.
    sim_loaded: bool,
    /// Registers the firmware reads that have no defined meaning yet.
    pub touched: std::collections::BTreeMap<(u8, u8), [u32; 2]>,
}

impl Default for Cbus {
    fn default() -> Self {
        let mut chip = [[0; 32]; 8];
        // AVILMA 1.05: the high nibble's top bit marks Vilma.
        chip[AVILMA][0] = 0x0295;
        // BETTY 2.1.
        chip[BETTY][0] = 0x0b21;
        chip[AVILMA][STATUS] = BATTERY_PRESENT | POWER_KEY_UP | SIM_SLOT_CLOSED;
        let mut adc = [0; 16];
        adc[ADC_BATTERY] = 640;
        adc[ADC_BSI] = 640;
        Cbus { data: 0, adc, registers: [0; 0x40], chip, current_due: None, sim_due: None, sim_loaded: false, touched: Default::default() }
    }
}

impl Cbus {
    pub fn read(&mut self, at: u32) -> u32 {
        match at {
            // Transfers finish at once, so the bus is never busy.
            0x08 => 0,
            0x20 => self.data,
            _ => self.registers[at as usize / 4],
        }
    }

    pub fn write(&mut self, at: u32, v: u32, now: u64) {
        self.registers[at as usize / 4] = v;
        // Command: slave address (3 bits), read flag, register (5 bits).
        let (slave, reg) = ((v >> 6 & 7) as usize, (v & 31) as usize);
        match at {
            0x18 => {
                self.touched.entry((slave as u8, reg as u8)).or_default()[0] += 1;
                self.data = self.chip_read(slave, reg) as u32;
            }
            0x1c => {
                self.touched.entry((slave as u8, reg as u8)).or_default()[1] += 1;
                let value = self.data as u16;
                self.chip_write(slave, reg, value, now);
            }
            0x20 => self.data = v,
            _ => {}
        }
    }

    fn chip_read(&mut self, slave: usize, reg: usize) -> u16 {
        let v = self.chip[slave][reg];
        match (slave, reg) {
            // The channel stays in bits 10-13; the conversion result replaces the rest.
            (AVILMA, ADC) => v & 0x3c00 | self.adc[(v >> 10 & 15) as usize],
            _ => v,
        }
    }

    /// Interrupt output of a power-management chip.
    pub fn interrupt(&self, slave: usize) -> bool {
        IRQ_MASK.iter().any(|&(s, mask)| s == slave && self.chip[s][IRQ_STATUS] & !self.chip[s][mask] != 0)
    }

    pub fn set_power_key(&mut self, down: bool) {
        let status = &mut self.chip[AVILMA][STATUS];
        *status = *status & !POWER_KEY_UP | if down { 0 } else { POWER_KEY_UP };
        self.chip[AVILMA][IRQ_STATUS] |= POWER_KEY_IRQ;
    }

    /// Cycle at which `run` is needed next.
    pub fn due(&self) -> Option<u64> {
        self.current_due.into_iter().chain(self.sim_due).min()
    }

    /// Finish whatever has run its time. The current measured stays 0: nothing is drawn.
    pub fn run(&mut self, now: u64) {
        if self.current_due.is_some_and(|due| now >= due) {
            self.current_due = None;
            self.chip[BETTY][IRQ_STATUS] |= CURRENT_IRQ;
        }
        if self.sim_due.is_some_and(|due| now >= due) {
            self.sim_due = None;
            self.chip[AVILMA][SIM_CONTROL] &= !SIM_TIMER_START;
            self.chip[AVILMA][IRQ_STATUS] |= SIM_TIMER_IRQ;
        }
    }

    fn chip_write(&mut self, slave: usize, reg: usize, v: u16, now: u64) {
        if (slave, reg) == (BETTY, CURRENT_CONTROL) {
            if v & CURRENT_START == 0 {
                self.current_due = None;
            } else if self.chip[BETTY][reg] & CURRENT_START == 0 {
                self.current_due = Some(now + self.chip[BETTY][CURRENT_TIMER].max(1) as u64 * CURRENT_UNIT);
            }
        }
        if (slave, reg) == (AVILMA, SIM_TIMER) {
            self.sim_loaded = true;
        }
        if (slave, reg) == (AVILMA, SIM_CONTROL) {
            // The bit is often written back unchanged while other bits change; only a fresh start
            // or a new count restarts the timer.
            if v & SIM_TIMER_START == 0 {
                self.sim_due = None;
            } else if self.sim_due.is_none() || self.sim_loaded {
                self.sim_loaded = false;
                self.sim_due = Some(now + self.chip[AVILMA][SIM_TIMER] as u64 * CPU_HZ / SLEEP_HZ);
            }
        }
        match (slave, reg) {
            (AVILMA | BETTY, 0) => {}
            // Interrupt status: writing a one acknowledges it.
            (AVILMA | BETTY, IRQ_STATUS) => self.chip[slave][IRQ_STATUS] &= !v,
            _ => self.chip[slave][reg] = v,
        }
    }
}

crate::state::state!(Cbus { data, adc, registers, chip, current_due, sim_due, sim_loaded } skip { touched });

#[cfg(test)]
mod tests {
    use super::*;

    fn write(c: &mut Cbus, reg: usize, v: u16, now: u64) {
        c.chip_write(AVILMA, reg, v, now);
    }

    #[test]
    fn sim_timer_runs_out_when_no_card_answers() {
        let mut c = Cbus::default();
        write(&mut c, IRQ_MASK[0].1, !SIM_TIMER_IRQ, 0);
        write(&mut c, SIM_TIMER, 32_768, 0);
        write(&mut c, SIM_CONTROL, SIM_TIMER_START, 0);
        // Rewriting the bit with another one does not restart the count.
        write(&mut c, SIM_CONTROL, SIM_TIMER_START | 1, CPU_HZ / 2);
        assert_eq!(c.due(), Some(CPU_HZ));
        c.run(CPU_HZ - 1);
        assert!(!c.interrupt(AVILMA));
        c.run(CPU_HZ);
        assert!(c.interrupt(AVILMA));
        write(&mut c, IRQ_STATUS, SIM_TIMER_IRQ, CPU_HZ);
        assert!(!c.interrupt(AVILMA));
        assert_eq!(c.due(), None);
    }

    #[test]
    fn stopping_the_sim_timer_cancels_it() {
        let mut c = Cbus::default();
        write(&mut c, SIM_TIMER, 100, 0);
        write(&mut c, SIM_CONTROL, SIM_TIMER_START, 0);
        write(&mut c, SIM_CONTROL, 0, 1);
        assert_eq!(c.due(), None);
    }
}

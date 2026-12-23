//! CBUS controller (0x2003_0700) with the AVILMA and BETTY power-management chips behind it.

use super::timer::CPU_HZ;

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
const ADC: usize = 0x08;
const STATUS: usize = 0x16;
const BATTERY_PRESENT: u16 = 1 << 8;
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
    pub due: Option<u64>,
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
        chip[AVILMA][STATUS] = BATTERY_PRESENT | POWER_KEY_UP;
        let mut adc = [0; 16];
        adc[ADC_BATTERY] = 640;
        adc[ADC_BSI] = 640;
        Cbus { data: 0, adc, registers: [0; 0x40], chip, due: None, touched: Default::default() }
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

    /// Finish the current measurement if its time is up. The result stays 0: nothing is drawn.
    pub fn run(&mut self, now: u64) {
        if self.due.is_some_and(|due| now >= due) {
            self.due = None;
            self.chip[BETTY][IRQ_STATUS] |= CURRENT_IRQ;
        }
    }

    fn chip_write(&mut self, slave: usize, reg: usize, v: u16, now: u64) {
        if (slave, reg) == (BETTY, CURRENT_CONTROL) {
            if v & CURRENT_START == 0 {
                self.due = None;
            } else if self.chip[BETTY][reg] & CURRENT_START == 0 {
                self.due = Some(now + self.chip[BETTY][CURRENT_TIMER].max(1) as u64 * CURRENT_UNIT);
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

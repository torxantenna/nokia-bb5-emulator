//! CBUS controller (0x2003_0700) with the AVILMA and BETTY power-management chips behind it.

use super::battery::Battery;
use super::timer::{CPU_HZ, SLEEP_HZ};

pub const AVILMA: usize = 1;
pub const BETTY: usize = 2;
/// Interrupt status, the same number in both chips, and each chip's mask register.
const IRQ_STATUS: usize = 1;
const IRQ_MASK: [(usize, usize); 2] = [(AVILMA, 2), (BETTY, 3)];
/// BETTY charging: strength of the current from the charger, 0 to 255, and in `CURRENT_CONTROL` a switch.
const CHARGE: usize = 0x04;
const CHARGE_ON: u16 = 1;
/// BETTY battery current measurement: start bit in `CURRENT_CONTROL`, length in `CURRENT_TIMER`, and the
/// result, signed, in fifths of a milliampere out of the battery. Repeats until the bit is cleared.
const CURRENT_CONTROL: usize = 0x08;
const CURRENT_START: u16 = 1 << 6;
const CURRENT_TIMER: usize = 0x0c;
const CURRENT: usize = 0x0d;
const CURRENT_IRQ: u16 = 1 << 7;
/// BETTY's lights: the screen's brightness, and switches for the screen and the keypad.
const BRIGHTNESS: usize = 0x05;
const LIGHTS: usize = 0x09;
const SCREEN_LIGHT: u16 = 1 << 8;
/// Inferred: the light the firmware puts out when the phone closes, and shortly before the screen's.
const KEYPAD_LIGHT: u16 = 1 << 7;
/// Length of one timer unit. Assumed: the firmware's self-test allows 313 ms for one.
const CURRENT_UNIT: u64 = CPU_HZ / 4;
/// AVILMA SIM card interface: control register, and its timer (32,768 Hz, inferred from the
/// firmware loading 65,530 for 2 s). The driver uses the timer to give up on a silent card.
const SIM_CONTROL: usize = 0x1c;
const SIM_TIMER_START: u16 = 1;
/// The timer starts over with each byte on the line: the longest silence allowed, not a pause to
/// keep. Inferred: the driver sets this bit when it waits for the card, and another before it sends.
const SIM_TIMER_SILENCE: u16 = 1 << 2;
const SIM_POWER: u16 = 1 << 3;
const SIM_TIMER: usize = 0x1d;
const SIM_TIMER_IRQ: u16 = 1 << 10;
/// AVILMA's clock, free-running from power-on: day and second, hour and minute, and the alarm's hour
/// and minute (an impossible minute turns it off). With `CLOCK_SET`, the last one sets the clock instead.
const CLOCK_DAY: usize = 0x03;
const CLOCK_HOUR: usize = 0x04;
const CLOCK_ALARM: usize = 0x05;
/// AVILMA's watchdog in seconds. Zero cuts the power; the count itself is not modelled.
const WATCHDOG: usize = 0x17;
/// Correction of the clock's speed; only kept.
const CLOCK_TRIM: usize = 6;
const CLOCK_SET: u16 = 1 << 15;
/// What the firmware writes for no alarm: an impossible minute, and bit 6.
const ALARM_OFF: u16 = 0x7d;
const SECOND_IRQ: u16 = 1 << 2;
const MINUTE_IRQ: u16 = 1 << 3;
const DAY_IRQ: u16 = 1 << 4;
const ALARM_IRQ: u16 = 1 << 5;
const ADC: usize = 0x08;
const STATUS: usize = 0x16;
const BATTERY_PRESENT: u16 = 1 << 8;
/// SIM slot closed. High even with no card fitted (inferred: with it low the firmware runs the SIM
/// timer without a handler and resets), so it probably follows the battery that covers the slot.
const SIM_SLOT_CLOSED: u16 = 1 << 13;
/// High while the power key is up. A press also raises interrupt 15 (bit 0).
const POWER_KEY_UP: u16 = 1 << 5;
const POWER_KEY_IRQ: u16 = 1;
/// A charger is plugged in. A change raises interrupt 1.
const CHARGER: u16 = 1 << 12;
const CHARGER_IRQ: u16 = 1 << 1;
const ADC_BSI: usize = 1;
const ADC_TEMPERATURE: usize = 2;
const ADC_CHARGER: usize = 3;
const ADC_BATTERY: usize = 8;
/// The battery's resistor that tells its type. A guess that the firmware takes for a battery it knows.
const BSI: u16 = 640;
/// The battery at 23 °C; the firmware charges between -30 and 80.
const ROOM: u16 = 340;
/// 5.0 V, as Nokia's chargers with the small plug give. The firmware takes 4.6 to 5.25 V for one of
/// those; it tests anything higher for other kinds, and complains if it knows none like it.
const FIVE_VOLTS: u16 = 385;

#[derive(Clone)]
pub struct Cbus {
    data: u32,
    pub battery: Battery,
    registers: [u32; 0x40],
    /// Chip registers, indexed by slave address and register number.
    pub chip: [[u16; 32]; 8],
    /// Cycle at which the current measurement ends.
    current_due: Option<u64>,
    /// Cycle at which the SIM timer runs out.
    sim_due: Option<u64>,
    /// Time on the clock in seconds, and the cycle at which it goes up.
    clock: u32,
    clock_due: u64,
    /// The firmware has cut the power.
    pub off: bool,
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
        Cbus { data: 0, battery: Battery::default(), registers: [0; 0x40], chip, current_due: None, sim_due: None, clock: 0, clock_due: CPU_HZ, off: false, touched: Default::default() }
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
            (AVILMA, ADC) => v & 0x3c00 | self.measure((v >> 10 & 15) as usize),
            (BETTY, CURRENT) => (self.current() * 5) as u16,
            (AVILMA, CLOCK_DAY) => (((self.clock / 86_400) << 8) | (self.clock % 60)) as u16,
            (AVILMA, CLOCK_HOUR) => (((self.clock / 3600 % 24) << 8) | (self.clock / 60 % 60)) as u16,
            _ => v,
        }
    }

    /// 10-bit result of a voltage measurement.
    fn measure(&self, channel: usize) -> u16 {
        match channel {
            ADC_BSI => BSI,
            ADC_TEMPERATURE => ROOM,
            ADC_CHARGER if self.charger() => FIVE_VOLTS,
            ADC_BATTERY => self.battery.measure(self.current()),
            _ => 0,
        }
    }

    /// What flows out of the battery, in milliamperes; negative while it charges.
    pub fn current(&self) -> i32 {
        let used = Battery::used(self.screen_light(), self.keypad_light());
        let on = self.charger() && self.chip[BETTY][CURRENT_CONTROL] & CHARGE_ON != 0;
        used - if on { self.battery.taken(self.chip[BETTY][CHARGE] as u8) } else { 0 }
    }

    pub fn charger(&self) -> bool {
        self.chip[AVILMA][STATUS] & CHARGER != 0
    }

    pub fn set_charger(&mut self, plugged: bool) {
        if plugged != self.charger() {
            self.chip[AVILMA][STATUS] ^= CHARGER;
            self.chip[AVILMA][IRQ_STATUS] |= CHARGER_IRQ;
        }
    }

    /// Interrupt output of a power-management chip.
    pub fn interrupt(&self, slave: usize) -> bool {
        IRQ_MASK.iter().any(|&(s, mask)| s == slave && self.chip[s][IRQ_STATUS] & !self.chip[s][mask] != 0)
    }

    /// The chips as they are after a reset at `now`; the clock goes on.
    pub fn restarted(&self, now: u64) -> Self {
        let mut new = Cbus { battery: self.battery.clone(), clock: self.clock, clock_due: self.clock_due, ..Default::default() };
        // The clock's own registers stay powered. The firmware takes a changed alarm to mean that the
        // clock had stopped, and asks for the time again.
        for reg in [CLOCK_ALARM, CLOCK_TRIM] {
            new.chip[AVILMA][reg] = self.chip[AVILMA][reg];
        }
        new.chip[AVILMA][STATUS] |= self.chip[AVILMA][STATUS] & CHARGER;
        // Seconds that passed while the phone was off.
        new.run(now);
        new.chip[AVILMA][IRQ_STATUS] = 0;
        new
    }

    /// The clock's registers as the firmware leaves them, with no alarm set; a phone finds them so
    /// when its clock has kept running. The clock shows `second` of the day; the date is in the PM.
    pub fn keep_clock(&mut self, second: u32) {
        self.clock = second % 86_400;
        self.chip[AVILMA][CLOCK_ALARM] = ALARM_OFF;
        self.chip[AVILMA][CLOCK_TRIM] = 0;
    }

    pub fn raise(&mut self, chip: usize, bit: usize) {
        self.chip[chip][IRQ_STATUS] |= 1 << bit;
    }

    pub fn set_power_key(&mut self, down: bool) {
        let status = &mut self.chip[AVILMA][STATUS];
        *status = *status & !POWER_KEY_UP | if down { 0 } else { POWER_KEY_UP };
        self.chip[AVILMA][IRQ_STATUS] |= POWER_KEY_IRQ;
    }

    /// Cycle at which `run` is needed next.
    pub fn due(&self) -> Option<u64> {
        self.current_due.into_iter().chain(self.sim_due).chain([self.clock_due]).min()
    }

    /// Finish whatever has run its time.
    pub fn run(&mut self, now: u64) {
        if self.current_due.is_some_and(|due| now >= due) {
            // It goes on measuring until stopped.
            self.current_due = Some(now + self.current_time());
            self.chip[BETTY][IRQ_STATUS] |= CURRENT_IRQ;
        }
        if self.sim_due.is_some_and(|due| now >= due) {
            self.sim_due = None;
            self.chip[AVILMA][IRQ_STATUS] |= SIM_TIMER_IRQ;
        }
        if now >= self.clock_due {
            self.clock_due += CPU_HZ;
            self.battery.second(self.current());
            // The day counter has eight bits.
            self.clock = (self.clock + 1) % (256 * 86_400);
            let mut events = SECOND_IRQ;
            if self.clock.is_multiple_of(60) {
                events |= MINUTE_IRQ;
                if self.chip_read(AVILMA, CLOCK_HOUR) == self.chip[AVILMA][CLOCK_ALARM] & 0x1f3f {
                    events |= ALARM_IRQ;
                }
            }
            if self.clock.is_multiple_of(86_400) {
                events |= DAY_IRQ;
            }
            self.chip[AVILMA][IRQ_STATUS] |= events;
        }
    }

    /// Brightness of the light behind the displays, 0 to 127.
    pub fn screen_light(&self) -> u8 {
        if self.off || self.chip[BETTY][LIGHTS] & SCREEN_LIGHT == 0 { 0 } else { self.chip[BETTY][BRIGHTNESS] as u8 & 0x7f }
    }

    pub fn keypad_light(&self) -> bool {
        !self.off && self.chip[BETTY][LIGHTS] & KEYPAD_LIGHT != 0
    }

    pub fn sim_powered(&self) -> bool {
        self.chip[AVILMA][SIM_CONTROL] & SIM_POWER != 0
    }

    /// A byte passed between phone and SIM card.
    pub fn sim_byte(&mut self, now: u64) {
        if self.sim_due.is_some() && self.chip[AVILMA][SIM_CONTROL] & SIM_TIMER_SILENCE != 0 {
            self.sim_due = Some(now + Self::sim_time(self.chip[AVILMA][SIM_TIMER]));
        }
    }

    fn current_time(&self) -> u64 {
        self.chip[BETTY][CURRENT_TIMER].max(1) as u64 * CURRENT_UNIT
    }

    fn sim_time(count: u16) -> u64 {
        count as u64 * CPU_HZ / SLEEP_HZ
    }

    fn chip_write(&mut self, slave: usize, reg: usize, v: u16, now: u64) {
        if (slave, reg) == (BETTY, CURRENT_CONTROL) {
            if v & CURRENT_START == 0 {
                self.current_due = None;
            } else if self.chip[BETTY][reg] & CURRENT_START == 0 {
                self.current_due = Some(now + self.current_time());
            }
        }
        // The start bit is often written back unchanged while others change; only setting it, or a
        // new count, starts the timer. For waits over 2 s the driver writes just the count again.
        let started = self.chip[AVILMA][SIM_CONTROL] & SIM_TIMER_START != 0;
        if (slave, reg) == (AVILMA, SIM_TIMER) && started {
            self.sim_due = Some(now + Self::sim_time(v));
        }
        if (slave, reg) == (AVILMA, SIM_CONTROL) {
            if v & SIM_TIMER_START == 0 {
                self.sim_due = None;
            } else if !started {
                self.sim_due = Some(now + Self::sim_time(self.chip[AVILMA][SIM_TIMER]));
            }
        }
        self.off |= (slave, reg) == (AVILMA, WATCHDOG) && v & 0x3f == 0;
        if (slave, reg) == (AVILMA, CLOCK_ALARM) && v & CLOCK_SET != 0 && v & 0x3f < 60 {
            self.clock = self.clock / 86_400 * 86_400 + (v as u32 >> 8 & 0x1f) * 3600 + (v as u32 & 0x3f) * 60;
            self.clock_due = now + CPU_HZ;
        }
        match (slave, reg) {
            (AVILMA | BETTY, 0) => {}
            // Interrupt status: writing a one acknowledges it.
            (AVILMA | BETTY, IRQ_STATUS) => self.chip[slave][IRQ_STATUS] &= !v,
            // The firmware writes only the day here, to start counting again.
            (AVILMA, CLOCK_DAY) => self.clock = self.clock % 86_400 + (v as u32 >> 8) * 86_400,
            _ => self.chip[slave][reg] = v,
        }
    }
}

crate::state::state!(Cbus { data, battery, registers, chip, current_due, sim_due, clock, clock_due, off } skip { touched });

#[cfg(test)]
mod tests {
    use super::*;

    fn write(c: &mut Cbus, reg: usize, v: u16, now: u64) {
        c.chip_write(AVILMA, reg, v, now);
    }

    #[test]
    fn clock_counts_and_wakes_the_alarm() {
        let mut c = Cbus::default();
        write(&mut c, CLOCK_ALARM, CLOCK_SET | 9 << 8 | 30, 0);
        assert_eq!(c.chip_read(AVILMA, CLOCK_HOUR), 9 << 8 | 30);
        write(&mut c, CLOCK_ALARM, CLOCK_SET, 0);
        write(&mut c, CLOCK_ALARM, 1 << 8 | 2, 0);
        for second in 1..=86_400 + 3723 {
            c.run(second * CPU_HZ);
            if second == 3720 {
                assert_eq!(c.chip[AVILMA][IRQ_STATUS], SECOND_IRQ | MINUTE_IRQ | ALARM_IRQ);
            }
            write(&mut c, IRQ_STATUS, u16::MAX, 0);
        }
        assert_eq!((c.chip_read(AVILMA, CLOCK_DAY), c.chip_read(AVILMA, CLOCK_HOUR)), (1 << 8 | 3, 1 << 8 | 2));
    }

    #[test]
    fn sim_timer_runs_out_when_no_card_answers() {
        let mut c = Cbus::default();
        write(&mut c, IRQ_MASK[0].1, !SIM_TIMER_IRQ, 0);
        write(&mut c, SIM_TIMER, 32_768, 0);
        write(&mut c, SIM_CONTROL, SIM_TIMER_START, 0);
        // Rewriting the bit with another one does not restart the count.
        write(&mut c, SIM_CONTROL, SIM_TIMER_START | SIM_POWER, CPU_HZ / 2);
        assert_eq!(c.sim_due, Some(CPU_HZ));
        c.run(CPU_HZ - 1);
        assert!(!c.interrupt(AVILMA));
        c.run(CPU_HZ);
        assert!(c.interrupt(AVILMA));
        write(&mut c, IRQ_STATUS, SIM_TIMER_IRQ, CPU_HZ);
        assert!(!c.interrupt(AVILMA));
        assert_eq!(c.sim_due, None);
        write(&mut c, SIM_TIMER, 3277, CPU_HZ);
        assert_eq!(c.sim_due.map(|due| due / (CPU_HZ / 100)), Some(110));
        // Only as a limit to silence does it start over with each byte.
        let due = c.sim_due;
        c.sim_byte(CPU_HZ + 5);
        assert_eq!(c.sim_due, due);
        write(&mut c, SIM_CONTROL, SIM_TIMER_START | SIM_TIMER_SILENCE, CPU_HZ + 5);
        c.sim_byte(CPU_HZ + 5);
        assert_eq!(c.sim_due, due.map(|due| due + 5));
    }

    #[test]
    fn charging_follows_the_plug_and_the_switch() {
        let mut c = Cbus::default();
        c.battery.set_percent(50);
        assert_eq!(c.measure(ADC_CHARGER), 0);
        c.set_charger(true);
        assert_eq!(c.chip[AVILMA][IRQ_STATUS], CHARGER_IRQ);
        assert_eq!(c.measure(ADC_CHARGER), FIVE_VOLTS);
        assert!((c.chip_read(BETTY, CURRENT) as i16) > 0);
        let resting = c.measure(ADC_BATTERY);
        c.chip_write(BETTY, CHARGE, 0xff, 0);
        c.chip_write(BETTY, CURRENT_CONTROL, CHARGE_ON, 0);
        assert!((c.chip_read(BETTY, CURRENT) as i16) < -2000);
        assert!(c.measure(ADC_BATTERY) > resting);
        for second in 1..=3600 {
            c.run(second * CPU_HZ);
        }
        assert!(c.battery.percent() > 80);
        // A reset leaves the plug in and the battery as it is; the switch is off then.
        let c = c.restarted(3600 * CPU_HZ);
        assert!(c.charger() && c.battery.percent() > 80 && c.current() > 0);
    }

    #[test]
    fn current_is_measured_until_stopped() {
        let mut c = Cbus::default();
        c.chip_write(BETTY, CURRENT_TIMER, 1, 0);
        c.chip_write(BETTY, CURRENT_CONTROL, CURRENT_START, 0);
        for n in 1..=3 {
            c.run(n * CURRENT_UNIT);
            assert_eq!(c.chip[BETTY][IRQ_STATUS], CURRENT_IRQ);
            c.chip_write(BETTY, IRQ_STATUS, CURRENT_IRQ, 0);
        }
        c.chip_write(BETTY, CURRENT_CONTROL, 0, 0);
        assert_eq!(c.current_due, None);
    }

    #[test]
    fn lights_have_a_switch_each() {
        let mut c = Cbus::default();
        c.chip_write(BETTY, BRIGHTNESS, 0x7f, 0);
        assert_eq!((c.screen_light(), c.keypad_light()), (0, false));
        c.chip_write(BETTY, LIGHTS, KEYPAD_LIGHT | SCREEN_LIGHT, 0);
        assert_eq!((c.screen_light(), c.keypad_light()), (127, true));
        c.chip_write(BETTY, LIGHTS, SCREEN_LIGHT, 0);
        assert_eq!((c.screen_light(), c.keypad_light()), (127, false));
    }

    #[test]
    fn stopping_the_sim_timer_cancels_it() {
        let mut c = Cbus::default();
        write(&mut c, SIM_TIMER, 100, 0);
        write(&mut c, SIM_CONTROL, SIM_TIMER_START, 0);
        write(&mut c, SIM_CONTROL, 0, 1);
        assert_eq!(c.sim_due, None);
    }
}

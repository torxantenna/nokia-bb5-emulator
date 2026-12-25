//! The battery: how much is in it, and the voltage and current that follow from it.

/// Nokia BL-5C: 1020 mAh, here in milliampere-seconds.
const CAPACITY: i32 = 1020 * 3600;
/// Resistance in milliohms, and the voltage at which charging stops, in millivolts.
const RESISTANCE: i32 = 150;
const FULL: i32 = 4200;
/// What the charger gives at most, in milliamperes.
const CHARGER: i32 = 500;

/// Voltage at rest by charge in percent. The general shape is a lithium cell's; the points are where the
/// firmware changes its bars (3664 mV and less is empty for it, then 3740, 3790 and 3850), so that each
/// bar stands for a quarter. Below 3400 mV it does not start; one that runs asks for a charger, and
/// switches itself off.
const REST: [(i32, i32); 6] = [(0, 3000), (5, 3664), (25, 3740), (50, 3790), (75, 3850), (100, FULL)];

#[derive(Debug, Clone)]
pub struct Battery {
    /// What is left, in milliampere-seconds.
    charge: i32,
}

impl Default for Battery {
    fn default() -> Self {
        Battery { charge: CAPACITY }
    }
}

impl Battery {
    pub fn percent(&self) -> u32 {
        // To the nearest, but only an empty battery shows 0.
        let near = (self.charge as i64 * 100 + CAPACITY as i64 / 2) / CAPACITY as i64;
        near.max((self.charge > 0) as i64) as u32
    }

    pub fn set_percent(&mut self, percent: u32) {
        self.charge = CAPACITY / 100 * percent.min(100) as i32;
        if percent >= 100 {
            self.charge = CAPACITY;
        }
    }

    /// Millivolts with nothing connected.
    fn rest(&self) -> i32 {
        // Tenths of a percent, or steps would show.
        let at = self.charge / (CAPACITY / 1000);
        let above = REST.iter().position(|&(p, _)| p * 10 > at).unwrap_or(REST.len() - 1);
        let ((p, v), (q, w)) = (REST[above - 1], REST[above]);
        v + (w - v) * (at.min(1000) - p * 10) / ((q - p) * 10)
    }

    /// The ADC's result with `current` milliamperes flowing out, as the firmware reads it: 2581 mV and
    /// 2.1357 mV for each millivolt at the converter, which has 1023 steps for 1350 mV.
    pub fn measure(&self, current: i32) -> u16 {
        let volts = self.rest() - current * RESISTANCE / 1000;
        ((volts - 2581).max(0) as i64 * 10_000 * 1023 / (21_357 * 1350)) as u16
    }

    /// Milliamperes that a charger pushes in at a strength of 0 to 255; less and less as the battery fills.
    pub fn taken(&self, strength: u8) -> i32 {
        (CHARGER * strength as i32 / 255).min((FULL - self.rest()) * 1000 / RESISTANCE)
    }

    /// Milliamperes that the phone uses. Rough: for standby about eight days, and the lights.
    pub fn used(screen: u8, keypad: bool) -> i32 {
        5 + screen as i32 * 80 / 127 + if keypad { 20 } else { 0 }
    }

    /// A second passes with `current` milliamperes flowing out.
    pub fn second(&mut self, current: i32) {
        self.charge = (self.charge - current).clamp(0, CAPACITY);
    }
}

crate::state::state!(Battery { charge });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voltage_follows_charge() {
        let mut b = Battery::default();
        assert_eq!((b.percent(), b.rest()), (100, FULL));
        let mut last = 0;
        for (percent, volts) in [(0, 3000), (5, 3664), (15, 3702), (25, 3740), (75, 3850), (100, FULL)] {
            b.set_percent(percent);
            assert_eq!((b.percent(), b.rest()), (percent, volts));
            assert!(b.measure(0) > last);
            last = b.measure(0);
        }
        // The firmware's own sums give back the voltage.
        assert!((2581 + 21_357 * (last as i32 * 1350 / 1023) / 10_000 - FULL).abs() < 5);
    }

    #[test]
    fn fills_in_a_few_hours_and_no_further() {
        let mut b = Battery::default();
        b.set_percent(0);
        let mut seconds = 0;
        while b.percent() < 99 {
            b.second(-b.taken(255));
            seconds += 1;
        }
        assert!((2 * 3600..4 * 3600).contains(&seconds), "{seconds}");
        b.set_percent(100);
        assert_eq!(b.taken(255), 0);
        b.set_percent(0);
        b.second(100);
        assert_eq!(b.percent(), 0);
    }
}

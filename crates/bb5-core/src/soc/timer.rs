//! Down-counting timers (0x20040100, 0x20040180) and the 32.768 kHz sleep counter (0x20040480).

/// Virtual CPU cycles per second; each instruction takes one. Chosen so that a timer tick is a
/// whole number of cycles. The real core is faster but spends more than a cycle per instruction.
pub const CPU_HZ: u64 = 96_000_000;
/// The firmware converts microseconds to ticks with a factor of 384 / 40.
pub const TIMER_HZ: u64 = 9_600_000;
const CYCLES_PER_TICK: u64 = CPU_HZ / TIMER_HZ;

/// Counts down through zero into negative numbers and interrupts once when it reaches zero.
#[derive(Default)]
pub struct Timer {
    /// Count at `since`.
    count: i32,
    /// Tick number of the last load.
    since: u64,
    armed: bool,
}

impl Timer {
    fn remaining(&self, now: u64) -> i32 {
        self.count.wrapping_sub((now / CYCLES_PER_TICK - self.since) as i32)
    }

    fn set(&mut self, count: i32, now: u64) {
        self.count = count;
        self.since = now / CYCLES_PER_TICK;
        self.armed = true;
    }

    /// Cycle at which the interrupt is due.
    pub fn due(&self) -> u64 {
        if self.armed { (self.since + self.count.max(0) as u64) * CYCLES_PER_TICK } else { u64::MAX }
    }

    /// True once per expiry.
    pub fn expire(&mut self, now: u64) -> bool {
        let fired = now >= self.due();
        self.armed &= !fired;
        fired
    }

    pub fn read(&self, offset: u32, now: u64) -> Option<u32> {
        match offset {
            0x28 => Some(self.remaining(now) as u32),
            // Load in progress.
            0x68 => Some(0),
            _ => None,
        }
    }

    pub fn write(&mut self, offset: u32, v: u32, now: u64) -> bool {
        match offset {
            // Start-up clears the count without expecting an interrupt.
            0x28 if v == 0 => *self = Timer { since: now / CYCLES_PER_TICK, ..Default::default() },
            0x28 => self.set(v as i32, now),
            // Adjusts the running count, so that time already elapsed is not lost.
            0x48 => self.set(self.remaining(now).wrapping_add(v as i32), now),
            _ => return false,
        }
        true
    }
}

/// Free-running 32.768 kHz count since power-on.
pub fn sleep_clock(cycles: u64) -> u32 {
    (cycles as u128 * 32_768 / CPU_HZ as u128) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_through_zero_and_fires_once() {
        let mut t = Timer::default();
        t.write(0x28, 100, 0);
        assert_eq!(t.read(0x28, 40 * CYCLES_PER_TICK), Some(60));
        assert!(!t.expire(99 * CYCLES_PER_TICK));
        assert!(t.expire(103 * CYCLES_PER_TICK));
        assert!(!t.expire(104 * CYCLES_PER_TICK));
        assert_eq!(t.read(0x28, 105 * CYCLES_PER_TICK), Some(-5i32 as u32));
        // The next period starts from the old deadline.
        t.write(0x48, 50, 110 * CYCLES_PER_TICK);
        assert_eq!(t.due(), 150 * CYCLES_PER_TICK);
    }

    #[test]
    fn sleep_clock_rate() {
        assert_eq!(sleep_clock(CPU_HZ), 32_768);
    }
}

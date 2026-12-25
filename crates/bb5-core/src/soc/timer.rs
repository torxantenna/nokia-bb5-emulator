//! Down-counting timers and the 32.768 kHz sleep counter (0x20040480).
//!
//! The OS timer (0x20040100) counts a quarter of the sleep clock: the firmware loads 40.96 counts per
//! kernel tick of 5 ms, and reckons 8.192 counts of this timer, but 32.768 of the sleep counter, to a
//! millisecond (03.43 0xf0509ae8). The microsecond timer (0x20040180) counts at 9.6 MHz.

/// Virtual CPU cycles per second; each instruction takes one. Chosen so that a timer tick is a
/// whole number of cycles. The real core is faster but spends more than a cycle per instruction.
pub const CPU_HZ: u64 = 96_000_000;
/// The firmware converts microseconds to ticks with a factor of 384 / 40.
pub const TIMER_HZ: u64 = 9_600_000;
pub const SLEEP_HZ: u64 = 32_768;
pub const OS_TIMER_HZ: u64 = SLEEP_HZ / 4;

/// Counts down through zero into negative numbers and interrupts once when it reaches zero.
pub struct Timer {
    hz: u64,
    /// Count at `since`.
    count: i32,
    /// Tick number of the last load.
    since: u64,
    armed: bool,
}

impl Timer {
    pub fn new(hz: u64) -> Self {
        Timer { hz, count: 0, since: 0, armed: false }
    }

    fn ticks(&self, now: u64) -> u64 {
        (now as u128 * self.hz as u128 / CPU_HZ as u128) as u64
    }

    fn remaining(&self, now: u64) -> i32 {
        self.count.wrapping_sub((self.ticks(now) - self.since) as i32)
    }

    fn set(&mut self, count: i32, now: u64) {
        self.count = count;
        self.since = self.ticks(now);
        self.armed = true;
    }

    /// Cycle at which the interrupt is due.
    pub fn due(&self) -> u64 {
        if !self.armed {
            return u64::MAX;
        }
        let tick = self.since + self.count.max(0) as u64;
        (tick as u128 * CPU_HZ as u128).div_ceil(self.hz as u128) as u64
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
            0x28 if v == 0 => *self = Timer { since: self.ticks(now), ..Timer::new(self.hz) },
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
    (cycles as u128 * SLEEP_HZ as u128 / CPU_HZ as u128) as u32
}

crate::state::state!(Timer { count, since, armed } skip { hz });

#[cfg(test)]
mod tests {
    use super::*;

    const CYCLES_PER_TICK: u64 = CPU_HZ / TIMER_HZ;

    #[test]
    fn counts_through_zero_and_fires_once() {
        let mut t = Timer::new(TIMER_HZ);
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
    fn slow_clock_is_due_when_its_tick_arrives() {
        let mut t = Timer::new(OS_TIMER_HZ);
        t.write(0x28, 41, 1_000_000);
        let due = t.due();
        assert!(!t.expire(due - 1));
        assert_eq!(t.read(0x28, due - 1), Some(1));
        assert_eq!(t.read(0x28, due), Some(0));
        assert!(t.expire(due));
    }

    #[test]
    fn sleep_clock_rate() {
        assert_eq!(sleep_clock(CPU_HZ), 32_768);
    }
}

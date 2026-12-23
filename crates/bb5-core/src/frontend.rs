//! What the browser and desktop front ends have in common.

use crate::soc::timer::CPU_HZ;
use crate::{Machine, Stop};

/// Cycles between looks at the outside world.
const SLICE: u64 = CPU_HZ / 1000;

/// Runs a phone against a real clock.
pub struct Pace {
    /// Real time, in milliseconds, up to which the phone has run.
    at: Option<f64>,
}

impl Default for Pace {
    fn default() -> Self {
        Pace { at: None }
    }
}

impl Pace {
    /// Catch up with real time, for at most `limit` milliseconds of work. `now` tells the time.
    /// A phone that cannot keep up runs slower instead of falling ever further behind.
    pub fn run(&mut self, m: &mut Machine, limit: f64, now: impl Fn() -> f64) -> Stop {
        let start = now();
        let at = self.at.get_or_insert(start);
        *at = at.max(start - 2.0 * limit);
        let slice = SLICE as f64 / CPU_HZ as f64 * 1000.0;
        while *at < now() && now() < start + limit {
            let stop = m.run(SLICE);
            *at += slice;
            if stop != Stop::Budget {
                return stop;
            }
        }
        Stop::Budget
    }
}

/// Switch on a phone that has just been put together, holding the power key for its first second.
pub fn switch_on(m: &mut Machine) -> Stop {
    m.soc.set_power_key(true);
    let stop = m.run(CPU_HZ);
    m.soc.set_power_key(false);
    stop
}

/// Why the phone is no longer running, in words.
pub fn describe(stop: Stop) -> Option<String> {
    match stop {
        Stop::Budget | Stop::Breakpoint(_) => None,
        Stop::PowerOff => Some("The phone is off. Hold END to switch it on.".into()),
        Stop::Hang(at) => Some(format!("The firmware stopped in an endless loop at {at:08x}.")),
        Stop::UnknownRom(at) => Some(format!("The firmware called boot ROM code we do not have, at {at:08x}.")),
        Stop::ExceptionLoop(at) => Some(format!("The firmware crashed in its own exception handler at {at:08x}.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_slow_host_drops_time_instead_of_piling_it_up() {
        // Erased flash decodes as an undefined instruction; only the pacing matters here.
        let mut m = Machine::new(vec![0; 1 << 20]);
        m.cpu.halted = true;
        let clock = Cell::new(0.0);
        let now = || {
            clock.set(clock.get() + 1.0);
            clock.get()
        };
        let mut pace = Pace::default();
        pace.run(&mut m, 10.0, now);
        clock.set(100_000.0);
        let before = m.soc.cycles;
        pace.run(&mut m, 10.0, now);
        assert!(m.soc.cycles - before <= 30 * SLICE);
    }
}

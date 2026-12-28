//! What the browser and desktop front ends have in common.

use crate::network::Stage;
use crate::sim::Sim;
use crate::soc::sd::Card;
use crate::soc::timer::CPU_HZ;
use crate::state::Error;
use crate::{Machine, Stop};
use std::collections::VecDeque;

/// Cycles between looks at the outside world.
const SLICE: u64 = CPU_HZ / 1000;

/// Runs a phone against a real clock.
#[derive(Default)]
pub struct Pace {
    /// Real time, in milliseconds, up to which the phone has run.
    at: Option<f64>,
}

impl Pace {
    /// Catch up with real time, for at most `limit` milliseconds of work. `now` tells the time.
    /// A phone that cannot keep up runs slower instead of falling ever further behind.
    pub fn run(&mut self, m: &mut Machine, limit: f64, now: impl Fn() -> f64) -> Stop {
        self.run_with(m, limit, now, |_| None)
    }

    /// The same for a phone that may follow another clock: `leash` tells for how many cycles it may run,
    /// or that it goes by real time.
    pub fn run_with(&mut self, m: &mut Machine, limit: f64, now: impl Fn() -> f64, mut leash: impl FnMut(&mut Machine) -> Option<u64>) -> Stop {
        let start = now();
        let at = self.at.get_or_insert(start);
        *at = at.max(start - 2.0 * limit);
        let slice = SLICE as f64 / CPU_HZ as f64 * 1000.0;
        while now() < start + limit {
            let stop = match leash(m) {
                Some(0) => break,
                Some(cycles) => {
                    *at = now();
                    m.run(cycles.min(SLICE))
                }
                None if *at < now() => {
                    *at += slice;
                    m.run(SLICE)
                }
                None => break,
            };
            if stop != Stop::Budget {
                return stop;
            }
        }
        Stop::Budget
    }
}

/// What to show of the phone besides its displays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Looks {
    /// How bright to show the displays, in percent. Without their light they can still be read, as in
    /// daylight.
    pub screen: u8,
    /// The keypad is lit.
    pub keypad: bool,
    pub vibrating: bool,
    /// What is left in the battery, in percent.
    pub battery: u8,
    /// A charger is plugged in.
    pub charger: bool,
    /// The phone is looking through its camera.
    pub camera: bool,
    /// The phone is listening to its microphone.
    pub microphone: bool,
}

impl Looks {
    pub fn of(m: &Machine) -> Looks {
        let cbus = &m.soc.cbus;
        let light = cbus.screen_light() as u32 * 45 / 127;
        Looks {
            screen: 55 + light as u8,
            keypad: cbus.keypad_light(),
            vibrating: !cbus.off && m.soc.dsp.vibrating,
            battery: cbus.battery.percent() as u8,
            charger: cbus.charger(),
            camera: !cbus.off && m.soc.camera_in_use(),
            microphone: !cbus.off && m.soc.recording(),
        }
    }
}

/// What to show of the made-up network, and what the person at the other end of a call can do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    /// The network and the call in words.
    pub text: String,
    /// The other end can take the call, be busy, hang up, and call the phone.
    pub answer: bool,
    pub busy: bool,
    pub hang_up: bool,
    pub ring: bool,
    /// Texts can be sent to the phone, if only to wait for it.
    pub texts: bool,
}

impl Line {
    pub fn of(m: &Machine) -> Line {
        let network = &m.soc.dsp.network;
        let none = |why: &str| Line { text: why.into(), texts: true, ..Line::default() };
        if m.soc.cbus.off {
            return none("The phone is off.");
        }
        if m.soc.simif.sim.is_none() {
            return none("No network without a SIM card.");
        }
        if !network.settings().on {
            return none("No coverage.");
        }
        let stage = network.stage();
        if stage == Stage::None && !network.gsm.reachable() {
            return none("The phone is looking for its network.");
        }
        let number = network.number();
        let who = if number.is_empty() { "a withheld number" } else { number };
        let calling = !network.incoming() && matches!(stage, Stage::Created | Stage::Proceeding | Stage::RingingThere);
        Line {
            text: match stage {
                Stage::None => "No call.".into(),
                Stage::Created | Stage::Proceeding => format!("Calling {who}."),
                Stage::RingingThere => format!("Calling {who}, where it rings."),
                Stage::Coming | Stage::RingingHere => format!("Being called by {who}."),
                Stage::Answered | Stage::Connected => format!("In a call with {who}."),
            },
            answer: calling,
            busy: calling,
            hang_up: stage != Stage::None,
            ring: stage == Stage::None,
            texts: true,
        }
    }
}

/// Samples to have in hand before playing: 60 ms.
const LEAD: usize = 48 * 60;

/// Evens out the arrival of sound between the phone and a sound device. When the phone cannot keep
/// up there are pauses, not noise.
#[derive(Default)]
pub struct Speaker {
    waiting: VecDeque<[i16; 2]>,
    playing: bool,
    last: [f32; 2],
    /// How far between two of the phone's samples the device is.
    between: f32,
}

impl Speaker {
    /// Sound from the phone, at 48 kHz.
    pub fn push(&mut self, sound: &[[i16; 2]]) {
        self.waiting.extend(sound);
        // Too far behind, for example after the device was asleep.
        if self.waiting.len() > 4 * LEAD {
            self.waiting.drain(..self.waiting.len() - LEAD);
        }
        self.playing |= self.waiting.len() >= LEAD;
    }

    /// Next sample for a device with this sample rate, from -1 to 1.
    pub fn next(&mut self, rate: u32) -> [f32; 2] {
        self.between += 48_000.0 / rate as f32;
        while self.between >= 1.0 {
            self.between -= 1.0;
            let sample = if self.playing { self.waiting.pop_front() } else { None };
            match sample {
                Some(s) => self.last = s.map(|v| v as f32 / 32768.0),
                None => {
                    self.playing = false;
                    self.last = self.last.map(|v| v * 0.99);
                }
            }
        }
        let next = if self.playing { self.waiting.front().map(|s| s.map(|v| v as f32 / 32768.0)) } else { None };
        let next = next.unwrap_or(self.last);
        std::array::from_fn(|i| self.last[i] + (next[i] - self.last[i]) * self.between)
    }
}

/// How a saved phone came back.
#[derive(Debug, PartialEq)]
pub enum Resumed {
    /// It goes on where it was.
    Continued,
    /// Saved by an earlier version of the emulator, so only what is in its flash is of use.
    Upgraded,
    /// Its memory card or SIM card has changed since, or is another one.
    OtherCard,
}

impl Resumed {
    /// What to tell the user.
    pub fn note(&self) -> &'static str {
        match self {
            Resumed::Continued => "",
            Resumed::Upgraded => "The phone was saved by an earlier version of the emulator: its settings and data are kept, and it starts again",
            Resumed::OtherCard => "The memory card or the SIM card was changed, so the phone starts again",
        }
    }
}

/// What can be put in a phone.
#[derive(Default)]
pub struct Slots {
    pub card: Option<Card>,
    pub sim: Option<Sim>,
}

impl Slots {
    pub fn take(m: &mut Machine) -> Slots {
        Slots { card: m.soc.mmc.card.take(), sim: m.soc.simif.sim.take() }
    }

    /// Put into a phone that is not running.
    pub fn fit(self, m: &mut Machine) {
        m.soc.mmc.card = self.card;
        m.soc.simif.sim = self.sim;
    }
}

/// Give a phone fresh from `Machine::new` what `Machine::save` stored, and its cards. Unless it can go
/// on, it is switched on again. A phone saved without a SIM goes on without, and leaves it in `slots`.
/// After an error the machine is no longer usable, and `slots` is as it was.
pub fn resume(m: &mut Machine, saved: &[u8], slots: &mut Slots) -> Result<Resumed, Error> {
    let how = match m.load(saved) {
        Ok(then) => {
            let sim = if then[1] == 0 { slots.sim.take() } else { None };
            m.soc.with_network(|n, _| n.gsm.packet.net.resumed());
            std::mem::take(slots).fit(m);
            slots.sim = sim;
            if then == m.cards() {
                return Ok(Resumed::Continued);
            }
            Resumed::OtherCard
        }
        Err(Error::Format) => {
            m.load_flash(saved)?;
            std::mem::take(slots).fit(m);
            Resumed::Upgraded
        }
        Err(e) => return Err(e),
    };
    m.power_on();
    switch_on(m);
    Ok(how)
}

/// Switch the phone off and on, whatever it was doing, with these cards in it. The phone looks for
/// them only when it starts, and holds on to what it knows of them.
pub fn restart_with(m: &mut Machine, slots: Slots) -> Stop {
    slots.fit(m);
    m.power_on();
    switch_on(m)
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
    fn the_speaker_waits_and_pauses_quietly() {
        let mut s = Speaker::default();
        s.push(&[[16384; 2]; 100]);
        assert_eq!(s.next(48_000), [0.0; 2]);
        assert_eq!(s.waiting.len(), 100, "waiting sound is kept");
        s.push(&[[16384; 2]; LEAD]);
        let heard: Vec<_> = (0..LEAD * 2).map(|_| s.next(96_000)[0]).collect();
        assert!(heard[10..].iter().all(|&v| v == 0.5));
        (0..2000).for_each(|_| assert!((0.0..=0.5).contains(&s.next(48_000)[0])));
        assert!(s.next(48_000)[0] < 0.001);
        s.push(&[[0; 2]; 100 * LEAD]);
        assert_eq!(s.waiting.len(), LEAD);
    }

    #[test]
    fn a_phone_saved_without_a_sim_leaves_it_out() {
        let phone = || Machine::new(vec![0; 1 << 20]);
        let empty = phone().save();
        let slots = || Slots { sim: Some(Sim::new()), ..Default::default() };
        let (mut m, mut spare) = (phone(), slots());
        assert_eq!(resume(&mut m, &empty, &mut spare), Ok(Resumed::Continued));
        assert!(m.soc.simif.sim.is_none() && spare.sim.is_some());
        spare.fit(&mut m);
        let with = m.save();
        let (mut m, mut same) = (phone(), slots());
        assert_eq!(resume(&mut m, &with, &mut same), Ok(Resumed::Continued));
        assert!(m.soc.simif.sim.is_some() && same.sim.is_none());
        let mut changed = slots();
        changed.sim.as_mut().unwrap().add_contact("Ann", "1").unwrap();
        assert_eq!(resume(&mut phone(), &with, &mut changed), Ok(Resumed::OtherCard));
        let mut kept = slots();
        assert!(resume(&mut phone(), b"BB5STA06", &mut kept).is_err() && kept.sim.is_some());
    }

    #[test]
    fn times() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1980, 1, 1), 3652);
        assert_eq!(days_from_civil(2026, 12, 25), 20_812);
        assert_eq!(parse_time("2026-12-25 14:30"), Some(20_812 * 86_400 + 14 * 3600 + 30 * 60));
        assert_eq!(parse_time("2026-12-25"), Some(20_812 * 86_400));
        assert_eq!(parse_time("2026-13-01 00:00"), None);
        assert_eq!(parse_time("now"), None);
    }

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
        // Another clock lets it go on for so long, and no longer.
        let (before, mut left) = (m.soc.cycles, 5 * SLICE / 2);
        pace.run_with(&mut m, 1000.0, now, |m| Some((before + left).saturating_sub(m.soc.cycles)));
        assert_eq!(m.soc.cycles - before, left);
        left = 0;
        pace.run_with(&mut m, 1000.0, now, |_| Some(left));
        assert_eq!(m.soc.cycles - before, 5 * SLICE / 2);
    }
}

/// The computer's date and time, in seconds from 1970-01-01 in its local time zone; for `Machine::set_clock`.
/// The browser has its own.
#[cfg(not(target_arch = "wasm32"))]
pub fn local_time() -> i64 {
    local::now()
}

#[cfg(unix)]
mod local {
    pub fn now() -> i64 {
        // SAFETY: time and localtime_r only write to the values passed to them.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&now, &mut tm).is_null() {
                return now as i64;
            }
            now as i64 + tm.tm_gmtoff as i64
        }
    }
}

#[cfg(windows)]
mod local {
    pub fn now() -> i64 {
        // SAFETY: GetLocalTime fills in the structure it is given.
        let t = unsafe {
            let mut t = std::mem::zeroed();
            windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
            t
        };
        super::days_from_civil(t.wYear as i64, t.wMonth as i64, t.wDay as i64) * 86_400
            + t.wHour as i64 * 3600
            + t.wMinute as i64 * 60
            + t.wSecond as i64
    }
}

#[cfg(not(any(unix, windows, target_arch = "wasm32")))]
mod local {
    pub fn now() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
    }
}

/// Days from 1970-01-01 to a date of the Gregorian calendar.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Seconds of that kind as "YYYY-MM-DD HH:MM".
pub fn written_time(time: i64) -> String {
    let (year, month, day) = crate::text::date(time.div_euclid(86_400));
    let minutes = time.rem_euclid(86_400) / 60;
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}", minutes / 60, minutes % 60)
}

/// "YYYY-MM-DD HH:MM", as seconds for `Machine::set_clock`.
pub fn parse_time(text: &str) -> Option<i64> {
    let (date, time) = text.trim().split_once([' ', 'T']).unwrap_or((text.trim(), "00:00"));
    let d: Vec<i64> = date.split('-').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let t: Vec<i64> = time.split(':').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let ([year, month, day], [hour, minute]) = (d[..].try_into().ok()?, t[..].try_into().ok()?);
    let valid = (1980..10_000).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day) && hour < 24 && minute < 60;
    valid.then(|| days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60)
}

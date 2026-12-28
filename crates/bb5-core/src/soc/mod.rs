//! RAP3G system-on-chip: physical memory map and devices.
//!
//! No public register documentation exists. Everything here was recovered from the firmware; see
//! docs/memory-map.md for the evidence behind each block.

pub mod battery;
pub mod camera;
pub mod cbus;
pub mod ccp;
pub mod dma;
pub mod dsp;
pub mod gpio;
pub mod i2c;
pub mod jpeg;
pub mod intc;
pub mod lcd;
pub mod nor;
pub mod timer;
pub mod ring;
pub mod otg;
pub mod mmc;
pub mod scene;
pub mod sd;
pub mod simif;
pub mod xti;

use crate::gsm::outside::Outside;
use crate::cpu::Bus;
use crate::network::Network;
use std::collections::BTreeMap;

pub const SDRAM_BASE: u32 = 0x1000_0000;
pub const SDRAM_SIZE: usize = 32 << 20;
pub const IRAM_BASE: u32 = 0x0800_0000;
pub const IRAM_SIZE: usize = 64 << 10;

/// Number of keypad keys.
pub const KEYS: usize = 26;

const I2C_SOURCE: usize = 0x7b;
/// GenIO outputs wired to the displays (chip selects active low, shared reset active low).
const LCD_SELECT: [usize; 2] = [26, 47];
const LCD_RESET: usize = 55;
/// GenIO output that switches the camera's supply on.
const CAMERA_POWER: usize = 0x36;
/// GenIO inputs from the displays' tearing signals.
const LCD_TEARING: [usize; 2] = [25, 46];
/// Assumed DMA pace, in cycles per byte.
const DMA_CYCLES: u64 = 4;
/// Interrupt sources of the two timers.
const TIMER_SOURCES: [usize; 2] = [0x2c, 0x24];

/// How often and from where an unmodelled register was touched.
#[derive(Clone, Debug, Default)]
pub struct Touch {
    pub reads: u64,
    pub writes: u64,
    pub first_pc: u32,
    pub last_pc: u32,
    pub last_write: u32,
}

pub struct Soc {
    pub nor: nor::Nor,
    pub sdram: Vec<u8>,
    pub iram: Vec<u8>,
    pub trace: xti::Xti,
    pub cbus: cbus::Cbus,
    pub intc: intc::Intc,
    pub gpio: gpio::Gpio,
    pub lcd: lcd::Lcd,
    pub dma: dma::Dma,
    pub dsp: dsp::Dsp,
    pub i2c: i2c::I2c,
    pub ccp: ccp::Ccp,
    pub ring: ring::Ring,
    pub otg: otg::Otg,
    pub mmc: mmc::Mmc,
    pub simif: simif::SimIf,
    /// Hardware semaphores shared with the DSP: true while free. Reading takes one.
    semaphores: [bool; 31],
    /// Scheduler tick, then the microsecond event timer.
    pub timers: [timer::Timer; 2],
    /// Cycle at which `tick` must run next.
    pub next_event: u64,
    /// Cycle up to which the processor may run on without a look at the devices; any access ends this.
    pub limit: u64,
    /// RAM contents while the controller is in the wrong mode for the fitted chip.
    parked_sdram: Vec<u8>,
    /// Last value written to registers without specific behaviour.
    registers: BTreeMap<u32, u32>,
    /// Accesses nothing models, by word address.
    pub unmodelled: BTreeMap<u32, Touch>,
    /// Address of the running instruction, for diagnostics.
    pub pc: u32,
    /// Virtual time in CPU cycles.
    pub cycles: u64,
    /// The firmware has asked for a reset.
    pub resetting: bool,
    /// Log each device access when set.
    pub verbose: bool,
}

fn get<const N: usize>(mem: &[u8], at: usize) -> [u8; N] {
    match mem.get(at..at + N) {
        Some(b) => b.try_into().unwrap(),
        None => [0; N],
    }
}
fn put<const N: usize>(mem: &mut [u8], at: usize, v: [u8; N]) {
    if let Some(b) = mem.get_mut(at..at + N) {
        b.copy_from_slice(&v);
    }
}

enum Region {
    Nor(u32),
    Sdram(usize),
    Iram(usize),
    Device,
}

#[inline]
fn region(pa: u32) -> Region {
    match pa >> 26 {
        0 | 1 => Region::Nor(pa),
        2 => Region::Iram((pa - IRAM_BASE) as usize),
        4 => Region::Sdram((pa - SDRAM_BASE) as usize % SDRAM_SIZE),
        _ => Region::Device,
    }
}

impl Soc {
    pub fn new(flash: Vec<u8>) -> Self {
        Soc {
            nor: nor::Nor::new(flash),
            sdram: vec![0; SDRAM_SIZE],
            iram: vec![0; IRAM_SIZE],
            trace: Default::default(),
            cbus: Default::default(),
            intc: Default::default(),
            gpio: Default::default(),
            lcd: Default::default(),
            dma: Default::default(),
            dsp: Default::default(),
            i2c: Default::default(),
            ccp: Default::default(),
            ring: Default::default(),
            otg: Default::default(),
            mmc: Default::default(),
            simif: Default::default(),
            semaphores: [false; 31],
            timers: [timer::Timer::new(timer::OS_TIMER_HZ), timer::Timer::new(timer::TIMER_HZ)],
            next_event: u64::MAX,
            limit: 0,
            parked_sdram: Vec::new(),
            registers: BTreeMap::new(),
            unmodelled: BTreeMap::new(),
            pc: 0,
            cycles: 0,
            resetting: false,
            verbose: false,
        }
    }

    /// Reset or switch on again: the flash, the clock and what the outside world drives stay. RAM
    /// survives a reset, and the firmware leaves its reason there.
    pub fn restart(&mut self, keep_ram: bool) {
        let mut old = std::mem::replace(self, Soc::new(Vec::new()));
        self.cycles = old.cycles;
        self.nor = old.nor;
        self.nor.reset();
        self.cbus = old.cbus.restarted(old.cycles);
        self.gpio.set_inputs_of(&old.gpio);
        self.i2c.camera.scene = old.i2c.camera.scene;
        self.i2c.camera.verbose = old.i2c.camera.verbose;
        self.trace = old.trace;
        self.unmodelled = old.unmodelled;
        self.verbose = old.verbose;
        self.dsp.log = old.dsp.log;
        self.dsp.network = old.dsp.network.restarted();
        self.dsp.outside = old.dsp.outside.map(Outside::restarted);
        self.mmc.verbose = old.mmc.verbose;
        self.mmc.insert(old.mmc.card);
        self.simif.verbose = old.simif.verbose;
        self.simif.commands = old.simif.commands;
        self.simif.sim = old.simif.sim;
        if keep_ram {
            self.iram = old.iram;
            self.sdram = if old.parked_sdram.is_empty() { old.sdram } else { old.parked_sdram };
        }
        self.schedule();
    }

    /// Take the sound since the last call, silence included: 48 kHz stereo.
    pub fn take_sound(&mut self) -> Vec<[i16; 2]> {
        self.dsp.take_sound(self.cycles)
    }

    /// The phone listens to its microphone.
    pub fn recording(&self) -> bool {
        self.dsp.recording(self.cycles)
    }

    /// What the microphone heard since the last call: 48 kHz, mono. Without calls it hears silence.
    pub fn hear(&mut self, sound: &[i16]) {
        self.dsp.hear(sound, self.cycles);
    }

    fn touch(&mut self, pa: u32) -> &mut Touch {
        let pc = self.pc;
        let t = self.unmodelled.entry(pa & !3).or_insert(Touch { first_pc: pc, ..Default::default() });
        t.last_pc = pc;
        t
    }

    fn stored(&self, pa: u32) -> u32 {
        self.registers.get(&(pa & !3)).copied().unwrap_or(0)
    }

    /// Run device events that have come due.
    #[cold]
    pub fn tick(&mut self) {
        for (timer, source) in self.timers.iter_mut().zip(TIMER_SOURCES) {
            if timer.expire(self.cycles) {
                self.intc.raise(source);
            }
        }
        for c in 0..dma::CHANNELS {
            if self.dma.finish(c, self.cycles) {
                self.intc.raise(c);
            }
        }
        if self.dsp.due.is_some_and(|due| self.cycles >= due) {
            self.dsp.run(self.cycles, &mut self.iram, &mut self.sdram);
            self.dsp_changed();
        }
        if self.lcd.due.is_some_and(|due| self.cycles >= due) {
            self.refresh();
        }
        if self.cbus.due().is_some_and(|due| self.cycles >= due) {
            self.cbus.run(self.cycles);
            self.wires();
        }
        if self.mmc.due().is_some_and(|due| self.cycles >= due) {
            self.mmc.run(self.cycles);
            self.card_changed();
        }
        if self.i2c.camera.due.is_some_and(|due| self.cycles >= due) {
            self.picture();
        }
        if self.simif.due().is_some_and(|due| self.cycles >= due) {
            let moved = self.simif.run(self.cycles);
            if moved.any {
                self.cbus.sim_byte(self.cycles);
            }
            if moved.sent {
                self.intc.raise(simif::SENT);
            }
            self.intc.set_level(simif::RECEIVED, self.simif.interrupt());
        }
        self.schedule();
    }

    /// What the camera sees from now on; the drawn landscape for none.
    pub fn show_camera(&mut self, picture: Option<scene::Picture>) {
        self.i2c.camera.scene.picture = picture;
    }

    /// Whether the phone looks at pictures from the camera.
    pub fn camera_in_use(&self) -> bool {
        self.i2c.camera.due.is_some() && self.ccp.on()
    }

    /// A picture from the camera is complete.
    fn picture(&mut self) {
        if self.ccp.on() {
            if self.dma.wants_picture() {
                let words = self.i2c.camera.frame();
                if let Some((target, count)) = self.dma.take_picture(words.len() as u32, self.cycles) {
                    for (i, word) in words[..count as usize].iter().enumerate() {
                        self.write32(target + i as u32 * 4, *word);
                    }
                }
            }
            self.ccp.frame_ended();
            self.intc.set_level(ccp::SOURCE, self.ccp.interrupt());
        }
        self.i2c.camera.next(self.cycles);
    }

    /// Let DMA and the card meet, and pass the controller's interrupt on.
    fn card_changed(&mut self) {
        if let Some((channel, t)) = self.mmc.wants_dma().and_then(|reading| self.dma.start_card(reading)) {
            self.transfer(channel, t);
        }
        self.intc.set_level(mmc::SOURCE, self.mmc.interrupt());
        self.schedule();
    }

    /// Give a phone loaded from a saved one the card that was in its slot then. The phone goes on
    /// using it, as nothing happened from where it stands.
    pub fn attach_card(&mut self, card: sd::Card) {
        self.mmc.card = Some(card);
    }

    /// Put a card in the slot, or take it out.
    pub fn insert_card(&mut self, card: Option<sd::Card>) -> Option<sd::Card> {
        let old = self.mmc.insert(card);
        self.card_changed();
        old
    }

    /// Keep the displays' tearing signals going.
    fn refresh(&mut self) {
        let due = self.lcd.due;
        self.lcd.refresh(self.cycles);
        if self.lcd.due != due {
            for (pin, high) in LCD_TEARING.into_iter().zip(self.lcd.tearing()) {
                self.gpio.set_input(pin, high);
            }
            self.wires();
            self.schedule();
        }
    }

    /// Pass the DSP's doorbells on to the interrupt controller.
    fn dsp_changed(&mut self) {
        for bit in 0..6 {
            self.intc.set_level(dsp::FIRST_SOURCE + bit, self.dsp.ringing() >> bit & 1 != 0);
        }
        self.schedule();
    }

    /// Carry the lines between the baseband and the power-management chips, then pass GenIO's
    /// interrupt requests on. The loopback paths are what the firmware's self-tests
    /// (ST_EAR_DATA_LOOP, ST_SIM_CLK_LOOP, ST_SIM_IO_CTRL_LOOP, ST_SLEEP_X_LOOP) switch on.
    fn wires(&mut self) {
        use gpio::{back, out};
        let avilma = &self.cbus.chip[cbus::AVILMA];
        let betty = &self.cbus.chip[cbus::BETTY];
        let line = |bit| self.gpio.serial_line(bit);
        let audio_loop = avilma[0x19] & 1 << 13 != 0 && avilma[0x18] & 1 << 4 != 0;
        let mic = audio_loop
            && match avilma[0x18] >> 5 & 7 {
                0 => line(out::EAR_DATA_B),
                4 => line(out::EAR_DATA_A),
                _ => false,
            };
        let digital_loop = avilma[0x0e] & 1 << 13 != 0;
        let sim = digital_loop && line(out::SIM_IO_CONTROL) && line(out::SIM_CLOCK);
        let sleep = digital_loop && betty[0x07] & 1 << 4 != 0 && line(out::SLEEP_X);
        self.gpio.set_input(back::MIC_DATA, mic);
        self.gpio.set_input(back::SIM_DATA, sim);
        self.gpio.set_input(back::SLEEP_CLOCK, sleep);
        self.gpio.set_input(gpio::AVILMA_IRQ, self.cbus.interrupt(cbus::AVILMA));
        self.gpio.set_input(gpio::BETTY_IRQ, self.cbus.interrupt(cbus::BETTY));
        for source in gpio::SOURCES {
            self.intc.set_level(source, self.gpio.requesting(source));
        }
    }

    /// Drive a GenIO input from outside.
    pub fn set_pin(&mut self, pin: usize, high: bool) {
        self.gpio.set_input(pin, high);
        self.wires();
    }

    /// Raise an interrupt in a power-management chip, to find out what the firmware does with it.
    pub fn raise_chip_interrupt(&mut self, chip: usize, bit: usize) {
        self.cbus.raise(chip, bit);
        self.wires();
    }

    /// Press or release a keypad key: a matrix number, or `KEYS - 1` for the one on its own line.
    pub fn set_key(&mut self, key: usize, down: bool) {
        if key == KEYS - 1 {
            self.gpio.set_input(gpio::SINGLE_KEY, !down);
        } else {
            self.gpio.set_key(key, down);
        }
        self.wires();
    }

    pub fn set_power_key(&mut self, down: bool) {
        self.cbus.set_power_key(down);
        self.wires();
    }

    /// Have the mobile network do something. What it tells the phone gets there at once, if the phone
    /// is on; what it tells a phone that is not on is lost.
    pub fn with_network<T>(&mut self, act: impl FnOnce(&mut Network, u64) -> T) -> T {
        let done = act(&mut self.dsp.network, self.cycles);
        if self.dsp.up() && !self.cbus.off {
            self.dsp.stir(self.cycles);
            self.schedule();
        }
        done
    }

    /// Exchange something with a network from outside, if the phone is turned to one. Returns that, and
    /// how many cycles the phone may run until it is as far as the network, if it follows one.
    pub fn with_outside<T: Default>(&mut self, act: impl FnOnce(&mut Outside) -> T) -> (Option<u64>, T) {
        let Some(outside) = &mut self.dsp.outside else { return (None, T::default()) };
        let done = act(outside);
        if self.cbus.off || !self.dsp.up() {
            self.dsp.outside.iter_mut().for_each(Outside::leave);
            return (None, done);
        }
        self.dsp.stir(self.cycles);
        self.schedule();
        (self.dsp.leash(self.cycles), done)
    }

    /// Plug a charger in, or pull it out.
    pub fn set_charger(&mut self, plugged: bool) {
        self.cbus.set_charger(plugged);
        self.wires();
    }

    fn transfer(&mut self, channel: usize, t: dma::Transfer) {
        let (mut unit, mut have) = (0u64, 0);
        let (mut source, mut target) = (t.source, t.target);
        for _ in 0..t.bytes / t.target_bytes {
            while have < t.target_bytes {
                let v = match t.source_bytes {
                    1 => self.read8(source) as u64,
                    2 => self.read16(source) as u64,
                    _ => self.read32(source) as u64,
                };
                unit |= v << (have * 8);
                have += t.source_bytes;
                source = source.wrapping_add(t.source_step);
            }
            match t.target_bytes {
                1 => self.write8(target, unit as u8),
                2 => self.write16(target, unit as u16),
                _ => self.write32(target, unit as u32),
            }
            unit >>= t.target_bytes * 8;
            have -= t.target_bytes;
            target = target.wrapping_add(t.target_step);
        }
        self.dma.channels[channel].done = Some(self.cycles + t.bytes as u64 * DMA_CYCLES);
        self.schedule();
    }

    fn schedule(&mut self) {
        if self.cbus.off || self.resetting {
            self.next_event = 0;
            return;
        }
        self.next_event = self
            .timers
            .iter()
            .map(|t| t.due())
            .chain(self.dma.channels.iter().filter_map(|c| c.done))
            .chain(self.dsp.due)
            .chain(self.cbus.due())
            .chain(self.lcd.due)
            .chain(self.mmc.due())
            .chain(self.simif.due())
            .chain(self.i2c.camera.due)
            .min()
            .unwrap();
    }

    /// Blocks where only some registers are understood; `None` falls back to plain storage.
    fn modelled_read(&mut self, pa: u32) -> Option<u32> {
        match pa {
            0x2002_2200..=0x2002_22ff => self.lcd.read(pa & 0xff),
            0x2003_1c00..=0x2003_1dff => self.gpio.read(pa & 0x1ff),
            0x2003_2700..=0x2003_277f => {
                let v = self.mmc.read(pa - mmc::BASE, self.cycles);
                if pa == mmc::PORT {
                    self.intc.set_level(mmc::SOURCE, self.mmc.interrupt());
                    self.schedule();
                }
                v
            }
            0x2003_6000..=0x2003_603f => {
                let v = self.simif.read(pa - simif::BASE);
                self.intc.set_level(simif::RECEIVED, self.simif.interrupt());
                v
            }
            0x2003_6700..=0x2003_673f => self.otg.read(pa - 0x2003_6700),
            0x2004_2400..=0x2004_27ff => self.ring.read(pa - 0x2004_2400),
            0x2002_0700..=0x2002_073f => {
                let v = self.ccp.read(pa - ccp::BASE);
                self.intc.set_level(ccp::SOURCE, self.ccp.interrupt());
                v
            }
            0x2003_2200..=0x2003_22ff => {
                let v = self.i2c.read(pa & 0xff);
                self.intc.set_level(I2C_SOURCE, self.i2c.interrupt());
                v
            }
            0x2004_0780..=0x2004_227f => self.dma.read(pa - 0x2004_0780),
            0x2004_0100..=0x2004_01ff => self.timers[(pa >> 7 & 1) as usize].read(pa & 0x7f, self.cycles),
            0x2004_0204..=0x2004_027f => Some(std::mem::take(&mut self.semaphores[(pa >> 2 & 31) as usize - 1]) as u32),
            0x4000_0000..=0x4000_00ff => self.intc.read(pa & 0xff),
            _ => None,
        }
    }

    fn modelled_write(&mut self, pa: u32, v: u32) -> bool {
        match pa {
            0x2002_2200..=0x2002_22ff => {
                let done = self.lcd.write(pa & 0xff, v);
                self.refresh();
                done
            }
            0x2003_1c00..=0x2003_1dff => {
                let done = self.gpio.write(pa & 0x1ff, v);
                self.lcd.selected = LCD_SELECT.map(|pin| !self.gpio.driven(pin));
                if !self.gpio.driven(LCD_RESET) {
                    self.lcd.panels.iter_mut().for_each(|p| p.reset());
                }
                self.i2c.camera.power(self.gpio.driven(CAMERA_POWER));
                self.wires();
                done
            }
            0x2003_2700..=0x2003_277f => {
                let done = self.mmc.write(pa - mmc::BASE, v, self.cycles);
                self.card_changed();
                done
            }
            0x2003_6000..=0x2003_603f => {
                let done = self.simif.write(pa - simif::BASE, v, self.cycles);
                if simif::SimIf::withdraws_sent(pa - simif::BASE, v) {
                    self.intc.withdraw(simif::SENT);
                }
                self.intc.set_level(simif::RECEIVED, self.simif.interrupt());
                self.schedule();
                done
            }
            0x2003_6700..=0x2003_673f => self.otg.write(pa - 0x2003_6700, v),
            0x2004_2400..=0x2004_27ff => self.ring.write(pa - 0x2004_2400, v),
            0x2002_0700..=0x2002_073f => {
                let done = self.ccp.write(pa - ccp::BASE, v);
                self.intc.set_level(ccp::SOURCE, self.ccp.interrupt());
                done
            }
            0x2003_2200..=0x2003_22ff => {
                let done = self.i2c.write(pa & 0xff, v, self.cycles);
                self.intc.set_level(I2C_SOURCE, self.i2c.interrupt());
                self.schedule();
                done
            }
            0x2004_0780..=0x2004_227f => {
                let (known, transfer) = self.dma.write(pa - 0x2004_0780, v);
                if let Some((channel, t)) = transfer {
                    if self.verbose {
                        eprintln!("  dma {channel}: {:08x} -> {:08x}, {} bytes", t.source, t.target, t.bytes);
                    }
                    self.transfer(channel, t);
                }
                self.card_changed();
                known
            }
            0x2004_0100..=0x2004_01ff => {
                let timer = (pa >> 7 & 1) as usize;
                // Loading a new count withdraws an expiry that was never served: the firmware
                // stops a timer only by disabling its source, then loads and enables again.
                if pa & 0x7f == 0x28 {
                    self.intc.withdraw(TIMER_SOURCES[timer]);
                }
                let done = self.timers[timer].write(pa & 0x7f, v, self.cycles);
                self.schedule();
                done
            }
            // Start-up writes 1 and a release writes -1; both leave it free.
            0x2004_0204..=0x2004_027f => {
                self.semaphores[(pa >> 2 & 31) as usize - 1] = v != 0;
                true
            }
            0x4000_0000..=0x4000_00ff => self.intc.write(pa & 0xff, v),
            _ => false,
        }
    }

    #[cold]
    fn device_read(&mut self, pa: u32, size: u32) -> u32 {
        self.limit = 0;
        let v = match pa {
            0x2003_0700..=0x2003_07ff => self.cbus.read(pa & 0xff),
            // Chip identity. The 3G variant has type 0; the version is a guess (docs/MISSING.md).
            0x2003_0300 => 0x0000_2000,
            // PLL control: bit 0 reports lock.
            0x2003_2d20 | 0x2003_2d40 | 0x2003_2d80 => self.stored(pa) | 1,
            0x2004_0490 => timer::sleep_clock(self.cycles),
            _ => match self.modelled_read(pa) {
                Some(v) => v,
                None => {
                    self.touch(pa).reads += 1;
                    self.stored(pa) >> ((pa & 3) * 8)
                }
            },
        };
        if self.verbose {
            eprintln!("  {:08x}: read{} {pa:08x} -> {v:x}", self.pc, size * 8);
        }
        v
    }

    #[cold]
    fn device_write(&mut self, pa: u32, v: u32, size: u32) {
        self.limit = 0;
        if self.verbose && !(0x2010_0000..0x2020_0000).contains(&pa) {
            eprintln!("  {:08x}: write{} {pa:08x} <- {v:x}", self.pc, size * 8);
        }
        if pa == 0x1400_0028 {
            // The fitted chip is DDR (mode 0x101); it does not answer in SDR mode (0x11).
            if (v == 0x11) == self.parked_sdram.is_empty() {
                std::mem::swap(&mut self.sdram, &mut self.parked_sdram);
            }
        }
        match pa {
            0x2010_0000..=0x201f_ffff => self.trace.write(pa & 0xf_ffff, v, size),
            0x2003_0700..=0x2003_07ff => {
                self.cbus.write(pa & 0xff, v, self.cycles);
                self.simif.power(self.cbus.sim_powered(), self.cycles);
                self.wires();
                self.schedule();
            }
            0x2003_2d20 | 0x2003_2d40 | 0x2003_2d80 => {
                self.registers.insert(pa, v);
            }
            // Reset request; the firmware writes 2 or 4 and waits for the end.
            0x2003_2d14 if v & 6 != 0 => {
                self.resetting = true;
                self.schedule();
            }
            // Requests a coherent sample of the sleep counter; ours always is.
            0x2004_0494 => {}
            // DSP reset release, and the doorbells between the two cores.
            0x2003_2d18 if v & 1 != 0 => {
                self.dsp.release(self.cycles);
                self.dsp_changed();
            }
            0x2004_0284 => {
                self.dsp.bell(v, self.cycles);
                self.schedule();
            }
            0x2004_0288 => {
                self.dsp.acknowledge(v);
                self.dsp_changed();
            }
            _ if self.modelled_write(pa, v) => {}
            _ => {
                let shift = (pa & 3) * 8;
                let mask = if size == 4 { u32::MAX } else { ((1 << (size * 8)) - 1) << shift };
                let merged = self.stored(pa) & !mask | v << shift & mask;
                self.registers.insert(pa & !3, merged);
                let t = self.touch(pa);
                t.writes += 1;
                t.last_write = v;
            }
        }
    }
}

macro_rules! access {
    ($read:ident, $write:ident, $t:ty, $size:expr) => {
        #[inline]
        fn $read(&mut self, pa: u32) -> $t {
            match region(pa) {
                Region::Sdram(at) => <$t>::from_le_bytes(get(&self.sdram, at)),
                Region::Nor(at) if self.nor.is_array() => <$t>::from_le_bytes(get(&self.nor.bytes, at as usize)),
                Region::Nor(at) => self.nor.read(at, self.cycles) as $t,
                Region::Iram(at) => <$t>::from_le_bytes(get(&self.iram, at)),
                Region::Device => self.device_read(pa, $size) as $t,
            }
        }
        #[inline]
        fn $write(&mut self, pa: u32, v: $t) {
            match region(pa) {
                Region::Sdram(at) => put(&mut self.sdram, at, v.to_le_bytes()),
                Region::Iram(at) => put(&mut self.iram, at, v.to_le_bytes()),
                Region::Nor(at) => self.nor.write(at, v as u32, $size, self.cycles),
                Region::Device => self.device_write(pa, v as u32, $size),
            }
        }
    };
}

/// A kilobyte of memory that holds code.
#[repr(transparent)]
pub(crate) struct Code([u8; 1024]);

impl Code {
    #[inline(always)]
    pub fn word(&self, at: u32) -> u32 {
        let at = at as usize & 0x3fc;
        u32::from_le_bytes([self.0[at], self.0[at + 1], self.0[at + 2], self.0[at + 3]])
    }
    #[inline(always)]
    pub fn half(&self, at: u32) -> u32 {
        let at = at as usize & 0x3fe;
        u16::from_le_bytes([self.0[at], self.0[at + 1]]) as u32
    }
}

impl Soc {
    /// The memory at the beginning of a physical page, if it is any.
    pub(crate) fn code(&self, pa: u32) -> Option<*const Code> {
        let (memory, at) = match region(pa) {
            Region::Nor(at) => (&self.nor.bytes, at as usize),
            Region::Sdram(at) => (&self.sdram, at),
            Region::Iram(at) => (&self.iram, at),
            Region::Device => return None,
        };
        // `Code` is bytes only, so any address will do.
        memory.get(at..at + 1024).map(|page| page.as_ptr().cast())
    }
}

impl Bus for Soc {
    access!(read8, write8, u8, 1);
    access!(read16, write16, u16, 2);
    access!(read32, write32, u32, 4);

    #[inline]
    fn fetch32(&mut self, pa: u32) -> u32 {
        match region(pa) {
            Region::Nor(at) => u32::from_le_bytes(get(&self.nor.bytes, at as usize)),
            Region::Sdram(at) => u32::from_le_bytes(get(&self.sdram, at)),
            Region::Iram(at) => u32::from_le_bytes(get(&self.iram, at)),
            Region::Device => 0,
        }
    }
}

crate::state::state!(Soc {
    nor, sdram, iram, trace, cbus, intc, gpio, lcd, dma, dsp, i2c, ccp, ring, otg, mmc, simif, semaphores, timers, next_event,
    parked_sdram, registers, pc, cycles, resetting
} skip { unmodelled, verbose, limit });

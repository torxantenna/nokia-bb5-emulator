//! The camera: an image processor from ST, which the firmware calls 0984, with an SMIA sensor behind
//! it. The firmware sets it up over I2C; pictures leave it through the serial receiver in `ccp`.

use super::timer::CPU_HZ;
use super::{jpeg, scene};

/// Address on the I2C bus.
pub const ADDRESS: u32 = 0x10;

/// Hardware revision in the upper half; the firmware accepts 3 and 4.
const REVISION: u16 = 0xbe07;
const SENSOR_BOOTED: u16 = 0x120c;
const SENSOR_MODEL: u16 = 0x120f;
const SENSOR_REVISION: u16 = 0x1212;
const SENSOR_MAKER: u16 = 0x1214;

/// ST's sensor of 1280 x 1024, one of the 21 the firmware knows.
const MAKER: u8 = 1;
const MODEL: u16 = 750;
const MODEL_REVISION: u8 = 3;

/// Requests to the sensor: what to do, where, with what value; the firmware changes the number of
/// the request, and the answer carries the same number.
const REQUEST: u16 = 0x0880;
const REQUEST_NUMBER: u16 = 0x0882;
const REQUEST_REGISTER: u16 = 0x0885;
const ANSWER_NUMBER: u16 = 0x0900;
const REQUEST_VALUE: u16 = 0x0981;

/// Modes. A command to stop leads to `STOPPED`; every other mode is its own command.
const STOP: u8 = 0x39;
const STOPPED: u8 = 0x11;
const READY: u8 = 0x12;
const STILL: u8 = 0x14;
const STREAM: u8 = 0x15;

/// There are two sets of registers for what to send, one for the viewfinder and one for stills.
struct Set {
    command: u16,
    state: u16,
    /// Low and high bytes of width and height, then the format.
    first: [u16; 5],
    /// The same for a second picture, and the register that turns it on.
    second: [u16; 5],
    with_second: u16,
    /// Part of the sensor to use: width, height.
    window: [u16; 2],
}
const SETS: [Set; 2] = [
    Set {
        command: 0x4700,
        state: 0x4780,
        first: [0x4884, 0x4886, 0x4888, 0x488a, 0x488c],
        second: [0x4898, 0x489a, 0x489c, 0x489e, 0x48a0],
        with_second: 0x4896,
        window: [0x3c15, 0x3c19],
    },
    Set {
        command: 0x8afb,
        state: 0x8aff,
        first: [0x8b12, 0x8b13, 0x8b14, 0x8b15, 0x8b16],
        second: [0x8b1c, 0x8b1d, 0x8b1e, 0x8b1f, 0x8b20],
        with_second: 0x8b1b,
        window: [0x89f0, 0x89f2],
    },
];
const WITH_SECOND: u8 = 0x55;

/// Zoom: the chip narrows the viewfinder's part of the sensor for as long as it is told to, and the
/// firmware reads back how far it has come. It sets the window of a still to match.
const ZOOM: u16 = 0x89e7;
const ZOOM_IN: u8 = 1;
const ZOOM_OUT: u8 = 2;
/// Width and height left of the viewfinder's window.
const ZOOMED: [u16; 2] = [0x8a02, 0x8a04];
/// The most the firmware asks for, in percent, and how far one picture is from the next.
const MOST_ZOOM: u32 = 426;
const ZOOM_STEP: u32 = 3;
/// Format of a picture; every other one the firmware asks for is taken for 16-bit colour. That
/// is wrong for 0x65, the pictures for a video recording, which the firmware can only throw away.
const JPEG: u8 = 0x66;
const QUALITY: u32 = 88;
/// Pictures per second.
const RATE: u64 = 15;

pub struct Camera {
    on: bool,
    regs: Vec<u8>,
    /// The register that the next byte goes to or comes from, and how many bytes of it have arrived.
    at: u16,
    arrived: u8,
    /// The register set that sends pictures, and when its next one is complete.
    set: usize,
    pub due: Option<u64>,
    pub scene: scene::Scene,
    pub verbose: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            on: false,
            regs: vec![0; 0x1_0000],
            at: 0,
            arrived: 2,
            set: 0,
            due: None,
            scene: Default::default(),
            verbose: false,
        }
    }
}

impl Camera {
    pub fn on(&self) -> bool {
        self.on
    }

    /// Follow the power supply. Everything set up is lost without it.
    pub fn power(&mut self, on: bool) {
        if self.on != on {
            if self.verbose {
                println!("  camera: {}", if on { "on" } else { "off" });
            }
            let scene = std::mem::take(&mut self.scene);
            *self = Camera { on, scene, verbose: self.verbose, ..Default::default() };
        }
    }

    /// The start of a transfer. Written data begins with a register address.
    pub fn select(&mut self, writing: bool) {
        self.arrived = if writing { 0 } else { 2 };
    }

    pub fn receive(&mut self, byte: u8, now: u64) {
        if self.arrived < 2 {
            self.at = self.at << 8 | byte as u16;
            self.arrived += 1;
            return;
        }
        if self.verbose {
            println!("  camera: {:04x} <- {byte:02x}", self.at);
        }
        self.regs[self.at as usize] = byte;
        self.written(self.at, byte, now);
        self.at = self.at.wrapping_add(1);
    }

    pub fn send(&mut self) -> u8 {
        let v = self.regs[self.at as usize];
        if self.verbose {
            println!("  camera: {:04x} -> {v:02x}", self.at);
        }
        self.at = self.at.wrapping_add(1);
        v
    }

    fn set16(&mut self, register: u16, v: u16) {
        self.regs[register as usize..][..2].copy_from_slice(&v.to_be_bytes());
    }

    fn get16(&self, register: u16) -> u16 {
        u16::from_be_bytes([self.regs[register as usize], self.regs[register as usize + 1]])
    }

    fn written(&mut self, register: u16, v: u8, now: u64) {
        match register {
            REVISION => self.regs[REVISION as usize] = v & 0xf | 0x30,
            REQUEST_NUMBER => {
                let at = self.get16(REQUEST_REGISTER);
                let request = self.regs[REQUEST as usize];
                let answer = match request {
                    0 => sensor(at) as u16,
                    1 => u16::from_be_bytes([sensor(at), sensor(at.wrapping_add(1))]),
                    // Writes; nothing the firmware sets there changes the picture.
                    _ => self.get16(REQUEST_VALUE),
                };
                if self.verbose {
                    println!("  sensor: {at:04x} {request} {answer:04x}");
                }
                self.set16(REQUEST_VALUE, answer);
                self.regs[ANSWER_NUMBER as usize] = v;
            }
            _ => {
                let window = SETS[0].window;
                if (window[0]..window[1] + 2).contains(&register) {
                    (0..2).for_each(|i| self.set16(ZOOMED[i], self.get16(window[i])));
                }
                if let Some(set) = SETS.iter().position(|s| s.command == register) {
                    self.enter(set, v, now);
                }
            }
        }
    }

    fn enter(&mut self, set: usize, mode: u8, now: u64) {
        self.regs[SETS[set].state as usize] = if mode == STOP { STOPPED } else { mode };
        self.set = set;
        self.due = matches!(mode, STILL | STREAM).then_some(now + CPU_HZ / RATE);
        if mode == READY {
            self.regs[SENSOR_BOOTED as usize] = 1;
            self.regs[SENSOR_MAKER as usize] = MAKER;
            self.set16(SENSOR_MODEL, MODEL);
            self.regs[SENSOR_REVISION as usize] = MODEL_REVISION;
        }
    }

    /// The picture that is complete now, in words as the receiver passes them on.
    pub fn frame(&self) -> Vec<u32> {
        let set = &SETS[self.set];
        let mut words = self.image(&set.first);
        if self.regs[set.with_second as usize] != WITH_SECOND {
            return words;
        }
        let mut second = self.image(&set.second);
        if self.regs[set.first[4] as usize] == JPEG {
            // The small picture follows a marker, and the marker ends a word.
            words.push(0xffbe);
        } else if second.len() >= words.len() {
            std::mem::swap(&mut words, &mut second);
        }
        words.extend(second);
        words
    }

    /// Keep sending. A picture nobody was ready for is lost.
    pub fn next(&mut self, now: u64) {
        self.due = Some(now + CPU_HZ / RATE);
        let whole = SETS[0].window.map(|r| self.get16(r) as u32);
        let wide = self.get16(ZOOMED[0]) as u32;
        let wide = match self.regs[ZOOM as usize] {
            ZOOM_IN => (wide * (100 - ZOOM_STEP) / 100).max(whole[0] * 100 / MOST_ZOOM),
            ZOOM_OUT => (wide * (100 + ZOOM_STEP) / 100).min(whole[0]),
            _ => return,
        };
        self.set16(ZOOMED[0], wide as u16);
        self.set16(ZOOMED[1], (wide * whole[1] / whole[0].max(1)) as u16);
    }

    /// One picture as set up in the given registers.
    fn image(&self, registers: &[u16; 5]) -> Vec<u32> {
        let r = registers.map(|r| self.regs[r as usize]);
        let (width, height) = (u16::from_le_bytes([r[0], r[1]]) as i64, u16::from_le_bytes([r[2], r[3]]) as i64);
        if width == 0 || height == 0 {
            return Vec::new();
        }
        let window = if self.set == 0 { ZOOMED } else { SETS[1].window }.map(|r| self.get16(r) as i64);
        let time = self.due.unwrap_or(0) / (CPU_HZ / 16);
        // The sensor lies on its side: its lines run down the phone, the first one at the right.
        let step = window[1] * 256 / height;
        let pixel = |x: i64, y: i64| {
            let down = (x * 2 + 1) * window[0] * 128 / width + (scene::HEIGHT as i64 - window[0]) * 128;
            let across = (y * 2 + 1) * window[1] * 128 / height + (scene::WIDTH as i64 - window[1]) * 128;
            self.scene.at(scene::WIDTH as i64 * 256 - across, down, step, time)
        };
        if r[4] == JPEG {
            let jpeg = jpeg::encode(width as usize, height as usize, QUALITY, |x, y| pixel(x as i64, y as i64));
            let mut bytes = protect(&jpeg);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
            return bytes.chunks_exact(4).map(|b| u32::from_be_bytes(b.try_into().unwrap())).collect();
        }
        let mut bytes = Vec::with_capacity((width * height * 2) as usize);
        for i in 0..width * height {
            let [r, g, b] = pixel(i % width, i / width).map(u16::from);
            bytes.extend((r >> 3 << 11 | g >> 2 << 5 | b >> 3).to_be_bytes());
        }
        // The first pixel of a word is the upper one, with its bytes swapped.
        bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap()).rotate_left(16)).collect()
    }
}

/// Keep data from looking like the receiver's synchronisation codes, as the CCP2 standard has it: a
/// byte that means nothing goes after every run of eight ones and eight zeros that ends a byte.
fn protect(data: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(data.len() + data.len() / 64);
    let mut before = [0u8; 2];
    for &byte in data {
        out.push(byte);
        let false_code = byte == 0 && (0..8).any(|n| {
            let ones = (0xff00u32 >> n) as u8;
            before[1] == !ones && before[0] & ones == ones
        });
        before = [before[1], byte];
        if false_code {
            out.push(0xa5);
            before = [byte, 0xa5];
        }
    }
    out
}

/// Registers of the sensor, as the SMIA standard places them.
fn sensor(at: u16) -> u8 {
    match at {
        0x0000 => MODEL.to_be_bytes()[0],
        0x0001 => MODEL.to_be_bytes()[1],
        0x0002 => MODEL_REVISION,
        0x0003 => MAKER,
        // SMIA version 1.0.
        0x0004 => 10,
        // The frame: one entry for the columns, two for the lines; 1280 visible columns, 2 lines of
        // other data, 1024 visible lines.
        0x0040 => 1,
        0x0041 => 0x12,
        0x0042 => 0x55,
        0x0044 => 0x10,
        0x0045 => 0x02,
        0x0046 => 0x54,
        _ => 0,
    }
}

crate::state::state!(Camera { on, regs, at, arrived, set, due } skip { scene, verbose });

#[cfg(test)]
mod tests {
    use super::*;

    fn set(camera: &mut Camera, register: u16, bytes: &[u8]) {
        camera.select(true);
        register.to_be_bytes().into_iter().chain(bytes.iter().copied()).for_each(|b| camera.receive(b, 0));
    }

    fn on() -> Camera {
        let mut camera = Camera::default();
        camera.power(true);
        camera
    }

    #[test]
    fn the_sensor_answers_through_the_processor() {
        let mut camera = on();
        set(&mut camera, REQUEST, &[1]);
        set(&mut camera, REQUEST_REGISTER, &0x0042u16.to_be_bytes());
        set(&mut camera, REQUEST_NUMBER, &[2]);
        set(&mut camera, ANSWER_NUMBER, &[]);
        camera.select(false);
        assert_eq!(camera.send(), 2);
        set(&mut camera, REQUEST_VALUE, &[]);
        assert_eq!([camera.send(), camera.send()], [0x55, 0x00]);
    }

    #[test]
    fn sends_what_the_set_in_use_says() {
        let mut camera = on();
        for (register, v) in SETS[0].first.into_iter().zip([64, 0, 48, 0, 0x68]) {
            set(&mut camera, register, &[v]);
        }
        for (register, v) in SETS[0].window.into_iter().zip([1280u16, 960]) {
            set(&mut camera, register, &v.to_be_bytes());
        }
        set(&mut camera, SETS[0].command, &[STREAM]);
        assert!(camera.due.is_some());
        assert_eq!(camera.frame().len(), 64 * 48 / 2);
        // The larger of two pictures goes first.
        for (register, v) in SETS[0].second.into_iter().zip([96, 0, 64, 0, 0x73]) {
            set(&mut camera, register, &[v]);
        }
        let alone = camera.frame();
        set(&mut camera, SETS[0].with_second, &[WITH_SECOND]);
        let both = camera.frame();
        assert_eq!(both.len(), (64 * 48 + 96 * 64) / 2);
        assert_eq!(both[96 * 64 / 2..], alone);
        set(&mut camera, SETS[0].command, &[STOP]);
        assert!(camera.due.is_none());
        camera.power(false);
        assert_eq!(camera.regs[SETS[0].with_second as usize], 0);
    }

    #[test]
    fn zooms_until_told_to_stop() {
        let mut camera = on();
        set(&mut camera, SETS[0].window[0], &[5, 0]);
        set(&mut camera, SETS[0].window[1], &[3, 192]);
        let used = |camera: &Camera| ZOOMED.map(|r| camera.get16(r));
        camera.next(0);
        assert_eq!(used(&camera), [1280, 960]);
        set(&mut camera, ZOOM, &[ZOOM_IN]);
        camera.next(0);
        assert_eq!(used(&camera), [1241, 930]);
        (0..100).for_each(|_| camera.next(0));
        assert_eq!(used(&camera), [300, 225]);
        set(&mut camera, ZOOM, &[4]);
        camera.next(0);
        assert_eq!(used(&camera), [300, 225]);
        set(&mut camera, ZOOM, &[ZOOM_OUT]);
        (0..100).for_each(|_| camera.next(0));
        assert_eq!(used(&camera), [1280, 960]);
    }

    #[test]
    fn protects_synchronisation_codes() {
        assert_eq!(protect(&[1, 0xff, 0, 2]), [1, 0xff, 0, 0xa5, 2]);
        assert_eq!(protect(&[0x80, 0x7f, 0, 2]), [0x80, 0x7f, 0, 0xa5, 2]);
        assert_eq!(protect(&[0x00, 0x7f, 0, 0, 2]), [0x00, 0x7f, 0, 0, 2]);
    }
}

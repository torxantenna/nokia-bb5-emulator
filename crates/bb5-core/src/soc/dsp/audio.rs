//! The DSP's audio device: Phonet resource 0xf3, as used by the firmware's audio engine (object 0x47).
//!
//! The engine mixes on the MCU and passes PCM through four ring buffers that the DSP provides. Each
//! request `n` is answered by `n + 1`; tones are not answered. The layouts below come from the engine's own message code;
//! ring sizes and the reading of the block lengths as sample rates are ours.

use super::CPU_HZ;
use std::collections::VecDeque;
use std::f32::consts::TAU;

/// The audio engine's Phonet object.
pub const ENGINE: u8 = 0x47;

/// Start, change or stop a tone.
const TONE: u8 = 0x00;
const INITIALISE: u8 = 0x30;
const CONFIGURE: u8 = 0x32;
/// The engine filled some blocks of a playback ring.
const FILLED: u8 = 0x34;
/// The engine emptied some blocks of a recording ring.
const EMPTIED: u8 = 0x36;
const CONNECT: u8 = 0x3b;
const DISCONNECT: u8 = 0x3d;
const STOP: u8 = 0x3f;

/// Blocks per ring. The engine refills a ring half at a time.
const BLOCKS: u32 = 8;

struct Ring {
    /// Bytes per block.
    block: u32,
    millis: u64,
    recording: bool,
}

/// Playback and recording at 48 kHz (stereo and mono, 32 bits a sample), then playback and recording
/// at 8 kHz (16 bits).
const RINGS: [Ring; 4] = [
    Ring { block: 1920, millis: 5, recording: false },
    Ring { block: 960, millis: 5, recording: true },
    Ring { block: 320, millis: 20, recording: false },
    Ring { block: 320, millis: 20, recording: true },
];

/// Shared memory all rings need.
pub const MEMORY: u32 = 4 * BLOCKS * 1920;

const SAMPLE_RATE: u64 = 48_000;
const CYCLES_PER_SAMPLE: u64 = CPU_HZ / SAMPLE_RATE;
/// Samples kept for a listener that is not taking them.
const BACKLOG: usize = 60 * SAMPLE_RATE as usize;
/// Samples a tone takes to swell or fade, against clicks.
const FADE: f32 = 96.0;
/// Loudness of a tone at full level. A choice of ours, to sit well beside music.
const TONE_LEVEL: f32 = 0.35 * 32768.0;

/// The tone generator: up to four sine waves.
#[derive(Default)]
struct Tone {
    /// Turns per sample, and where in the turn each wave is.
    waves: [(f32, f32); 4],
    level: f32,
    target: f32,
}

impl Tone {
    /// `level` is a fraction in 16 bits and the frequencies are in quarter hertz, all zero for silence.
    fn set(&mut self, message: &[u8]) {
        let half = |i: usize| message.get(i..i + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
        let frequencies = [4, 6, 8, 10].map(half);
        let count = frequencies.iter().filter(|&&f| f != 0).count();
        if count == 0 {
            self.target = 0.0;
            return;
        }
        for (wave, f) in self.waves.iter_mut().zip(frequencies) {
            wave.0 = f as f32 / 4.0 / SAMPLE_RATE as f32;
        }
        self.target = half(2).min(0x7fff) as f32 / 32768.0 / count as f32;
    }

    fn sample(&mut self) -> f32 {
        self.level += (self.target - self.level).clamp(-1.0 / FADE, 1.0 / FADE);
        if self.level == 0.0 {
            self.waves = Default::default();
            return 0.0;
        }
        let mut sum = 0.0;
        for (step, turn) in &mut self.waves {
            sum += (*turn * TAU).sin();
            *turn = (*turn + *step).fract();
        }
        sum * self.level * TONE_LEVEL
    }
}

/// Everything heard, on the phone's own clock. Positions count samples since power-on.
#[derive(Default)]
struct Mixer {
    /// Position of the first sample kept; `None` until something is heard or asked for.
    start: Option<u64>,
    samples: VecDeque<[f32; 2]>,
    tone: Tone,
    /// How far the tone generator has got.
    toned: u64,
}

impl Mixer {
    /// Run the tone generator up to a cycle.
    fn run(&mut self, now: u64) {
        let now = now / CYCLES_PER_SAMPLE;
        let start = self.start.get_or_insert_with(|| {
            self.toned = now;
            now
        });
        self.toned = self.toned.max(now.saturating_sub(BACKLOG as u64));
        while self.toned < now {
            let v = self.tone.sample();
            let at = (self.toned - *start) as usize;
            if at >= self.samples.len() {
                self.samples.resize(at + 1, [0.0; 2]);
            }
            let s = &mut self.samples[at];
            *s = [s[0] + v, s[1] + v];
            self.toned += 1;
        }
        let extra = self.samples.len().saturating_sub(BACKLOG + SAMPLE_RATE as usize);
        self.samples.drain(..extra);
        *start += extra as u64;
    }

    fn add(&mut self, at: u64, sound: impl Iterator<Item = [i16; 2]>) {
        let Some(start) = self.start else { return };
        let first = (at / CYCLES_PER_SAMPLE).saturating_sub(start) as usize;
        for (i, v) in (first..).zip(sound) {
            if i >= self.samples.len() {
                self.samples.resize(i + 1, [0.0; 2]);
            }
            let s = &mut self.samples[i];
            *s = [s[0] + v[0] as f32, s[1] + v[1] as f32];
        }
    }

    fn take(&mut self, now: u64) -> Vec<[i16; 2]> {
        self.run(now);
        let start = self.start.unwrap_or(0);
        let count = ((now / CYCLES_PER_SAMPLE).saturating_sub(start) as usize).min(self.samples.len());
        self.start = Some(start + count as u64);
        self.samples.drain(..count).map(|s| s.map(|v| v as i16)).collect()
    }
}

#[derive(Default)]
pub struct Audio {
    /// The DSP's position in each ring, in bytes, and when it gets there.
    position: [(u32, u64); 4],
    mixer: Mixer,
}

impl Audio {
    /// Take the sound up to now: 48 kHz stereo.
    pub fn take(&mut self, now: u64) -> Vec<[i16; 2]> {
        self.mixer.take(now)
    }

    /// After a reset of the DSP: silence, but what was already heard stays.
    pub fn restarted(&mut self) -> Audio {
        let mut mixer = std::mem::take(&mut self.mixer);
        mixer.tone.target = 0.0;
        Audio { position: Default::default(), mixer }
    }

    /// Answer a request, given without its Phonet header. `base` is where the rings start in `sdram`;
    /// the engine wants the DSP's own addresses, which are the same. Returns when to reply, and the reply.
    pub fn request(&mut self, request: &[u8], now: u64, sdram: &mut [u8], base: u32) -> Option<(u64, Vec<u8>)> {
        let &[stream, kind, ref rest @ ..] = request else { return None };
        let byte = |i: usize| rest.get(i).copied().unwrap_or(0);
        // Zero is a success code; the engine asserts if it gets 1.
        let mut reply = vec![stream, kind + 1, byte(0), byte(1)];
        let ring = byte(1) as usize % RINGS.len();
        let mut at = now;
        self.mixer.run(now);
        match kind {
            TONE => {
                self.mixer.tone.set(rest);
                return None;
            }
            INITIALISE => {
                for i in 0..RINGS.len() as u32 {
                    reply.extend((base + i * MEMORY / 4).to_be_bytes());
                }
                for ring in &RINGS {
                    reply.extend((ring.block * BLOCKS).to_be_bytes());
                }
            }
            CONFIGURE => {
                self.position[ring] = (0, now);
                reply.extend([0; 4]);
            }
            FILLED | EMPTIED => {
                let Ring { block, millis, recording } = RINGS[ring];
                let count = u16::from_be_bytes([byte(6), byte(7)]) as u32;
                let (from, ready) = self.position[ring];
                let start = (base + ring as u32 * MEMORY / 4) as usize;
                let blocks = (0..count).map(|i| start + ((from + i * block) % (block * BLOCKS)) as usize);
                for (i, at) in blocks.enumerate() {
                    let block = sdram.get_mut(at..at + block as usize).unwrap_or_default();
                    let when = ready.max(now) + i as u64 * millis * CPU_HZ / 1000;
                    match recording {
                        true => block.fill(0),
                        false => self.play(ring, block, when),
                    }
                }
                let to = (from + count * block) % (block * BLOCKS);
                // Playback: ask for the other half as soon as this one starts, so that there is time to
                // fill it. Recording: these blocks are free to record into again once they are full.
                let start = ready.max(now);
                let end = start + count as u64 * millis * CPU_HZ / 1000;
                at = if recording { end } else { start };
                self.position[ring] = (to, end);
                reply.extend(to.to_be_bytes());
            }
            CONNECT => reply.extend([0; 4]),
            DISCONNECT => reply.extend([0; 4]),
            // Here the result comes first.
            STOP => reply[2..].fill(0),
            _ => return None,
        }
        Some((at, reply))
    }

    /// A 48 kHz block holds all left samples, then all right ones, with full scale at 24 bits plus sign;
    /// an 8 kHz one is mono.
    fn play(&mut self, ring: usize, block: &[u8], when: u64) {
        let sample = |b: &[u8]| i16::from_le_bytes([b[0], b[1]]);
        if ring == 0 {
            let (left, right) = block.split_at(block.len() / 2);
            let wide = |b: &[u8]| (i32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 9).clamp(-0x8000, 0x7fff) as i16;
            self.mixer.add(when, left.chunks_exact(4).zip(right.chunks_exact(4)).map(|(l, r)| [wide(l), wide(r)]));
        } else {
            self.mixer.add(when, block.chunks_exact(2).flat_map(|b| [[sample(b); 2]; 6]));
        }
    }
}

crate::state::state!(Audio { position } skip { mixer });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_is_paced_and_kept() {
        let mut audio = Audio::default();
        let mut memory = vec![0; MEMORY as usize];
        let (_, reply) = audio.request(&[0, INITIALISE, 0, 0], 0, &mut memory, 0x8000_0000).unwrap();
        assert_eq!((reply.len(), &reply[4..8], &reply[20..24]), (36, &[0x80, 0, 0, 0][..], &(1920 * BLOCKS).to_be_bytes()[..]));

        memory[0..4].copy_from_slice(&(5i32 << 9).to_le_bytes());
        memory[960..964].copy_from_slice(&(-7i32 << 9).to_le_bytes());
        let filled = [0, FILLED, 0, 0, 0, 0, 0, 0, 0, 4];
        let (first, reply) = audio.request(&filled, 0, &mut memory, 0).unwrap();
        assert_eq!((first, &reply[4..]), (0, &(4 * 1920u32).to_be_bytes()[..]));
        // The next half starts when the first ends, 20 ms on, and wraps to the start of the ring.
        let (second, reply) = audio.request(&filled, 10, &mut memory, 0).unwrap();
        assert_eq!((second, &reply[4..]), (CPU_HZ / 50, &[0; 4][..]));
        // Heard when the ring gets there, not when it was filled.
        let heard = audio.take(CPU_HZ / 50);
        assert_eq!((heard.len(), heard[0], heard[1]), (960, [5, -7], [0, 0]));
        assert_eq!(audio.take(CPU_HZ / 25).len(), 960);
    }

    #[test]
    fn tones_have_the_right_pitch_and_stop() {
        let mut audio = Audio::default();
        // Key 5: 1336 Hz and 770 Hz.
        let on = [1, TONE, 0, 0xe1, 0x50, 0xf3, 0x14, 0xe0, 0x0c, 0x08, 0, 0, 0, 0, 0, 0, 0xff];
        assert!(audio.request(&on, 0, &mut [], 0).is_none());
        let heard = audio.take(CPU_HZ / 2);
        let strength = |hz: f32| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, s) in heard.iter().enumerate() {
                let turn = i as f32 * hz / 48_000.0 * TAU;
                re += s[0] as f32 * turn.cos();
                im += s[0] as f32 * turn.sin();
            }
            re.hypot(im) / heard.len() as f32
        };
        assert!(strength(1336.0) > 1000.0 && strength(770.0) > 1000.0);
        assert!(strength(1209.0) < 50.0 && strength(852.0) < 50.0);
        assert!(audio.request(&[1, TONE, 0, 0, 0, 0, 0, 0, 0, 0], CPU_HZ / 2, &mut [], 0).is_none());
        let after = audio.take(CPU_HZ);
        assert_eq!(after.len(), 24_000);
        assert!(after[..50].iter().any(|s| s[0] != 0) && after[96..].iter().all(|s| s[0] == 0));
    }

    #[test]
    fn unheard_sound_does_not_pile_up() {
        let mut audio = Audio::default();
        audio.take(0);
        assert!(audio.take(1000 * CPU_HZ).len() <= BACKLOG + SAMPLE_RATE as usize);
    }
}

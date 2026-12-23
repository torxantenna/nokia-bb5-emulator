//! The DSP's audio device: Phonet resource 0xf3, as used by the firmware's audio engine (object 0x47).
//!
//! The engine mixes on the MCU and passes PCM through four ring buffers that the DSP provides. Each
//! request `n` is answered by `n + 1`. The layouts below come from the engine's own message code;
//! ring sizes and the reading of the block lengths as sample rates are ours.

use super::CPU_HZ;

/// The audio engine's Phonet object.
pub const ENGINE: u8 = 0x47;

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

/// Playback and recording at 48 kHz (stereo and mono), then playback and recording at 8 kHz.
const RINGS: [Ring; 4] = [
    Ring { block: 1920, millis: 10, recording: false },
    Ring { block: 960, millis: 10, recording: true },
    Ring { block: 320, millis: 20, recording: false },
    Ring { block: 320, millis: 20, recording: true },
];

/// Shared memory all rings need.
pub const MEMORY: u32 = 4 * BLOCKS * 1920;

/// 48 kHz stereo samples kept for a listener that is not taking them.
const BACKLOG: usize = 48_000 * 60;

pub struct Audio {
    /// The DSP's position in each ring, in bytes, and when it gets there.
    position: [(u32, u64); 4],
    /// 48 kHz stereo sound played so far and not yet taken.
    pub played: Vec<[i16; 2]>,
}

impl Default for Audio {
    fn default() -> Audio {
        Audio { position: [(0, 0); 4], played: vec![] }
    }
}

impl Audio {
    /// Answer a request, given without its Phonet header. `base` is where the rings start in `sdram`,
    /// and `mapped` is the address the MCU sees them at. Returns when to reply, and the reply.
    pub fn request(&mut self, request: &[u8], now: u64, sdram: &mut [u8], base: u32, mapped: u32) -> Option<(u64, Vec<u8>)> {
        let &[stream, kind, ref rest @ ..] = request else { return None };
        let byte = |i: usize| rest.get(i).copied().unwrap_or(0);
        // Zero is a success code; the engine asserts if it gets 1.
        let mut reply = vec![stream, kind + 1, byte(0), byte(1)];
        let ring = byte(1) as usize % RINGS.len();
        let mut at = now;
        match kind {
            INITIALISE => {
                for i in 0..RINGS.len() as u32 {
                    reply.extend((mapped + i * MEMORY / 4).to_be_bytes());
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
                for at in blocks {
                    let block = sdram.get_mut(at..at + block as usize).unwrap_or_default();
                    match recording {
                        true => block.fill(0),
                        false if ring == 0 => self.play(block),
                        false => {}
                    }
                }
                let to = (from + count * block) % (block * BLOCKS);
                at = ready.max(now) + count as u64 * millis * CPU_HZ / 1000;
                self.position[ring] = (to, at);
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

    /// A block holds all left samples, then all right ones.
    fn play(&mut self, block: &[u8]) {
        if self.played.len() > BACKLOG {
            self.played.clear();
        }
        let (left, right) = block.split_at(block.len() / 2);
        let sample = |b: &[u8]| i16::from_le_bytes([b[0], b[1]]);
        self.played.extend(left.chunks_exact(2).zip(right.chunks_exact(2)).map(|(l, r)| [sample(l), sample(r)]));
    }
}

crate::state::state!(Audio { position } skip { played });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_is_paced_and_kept() {
        let mut audio = Audio::default();
        let mut memory = vec![0; MEMORY as usize];
        let (_, reply) = audio.request(&[0, INITIALISE, 0, 0], 0, &mut memory, 0, 0x8000_0000).unwrap();
        assert_eq!((reply.len(), &reply[4..8], &reply[20..24]), (36, &[0x80, 0, 0, 0][..], &(1920 * BLOCKS).to_be_bytes()[..]));

        memory[0..2].copy_from_slice(&5i16.to_le_bytes());
        memory[960..962].copy_from_slice(&(-7i16).to_le_bytes());
        let filled = [0, FILLED, 0, 0, 0, 0, 0, 0, 0, 4];
        let (first, reply) = audio.request(&filled, 0, &mut memory, 0, 0).unwrap();
        assert_eq!((first, &reply[4..]), (CPU_HZ / 25, &(4 * 1920u32).to_be_bytes()[..]));
        // The next half starts when the first ends, and wraps to the start of the ring.
        let (second, reply) = audio.request(&filled, 10, &mut memory, 0, 0).unwrap();
        assert_eq!((second, &reply[4..]), (2 * CPU_HZ / 25, &[0; 4][..]));
        assert_eq!((audio.played.len(), audio.played[0]), (8 * 480, [5, -7]));
    }
}

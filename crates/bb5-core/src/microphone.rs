//! Sound for the phone's microphone, as the front ends get it.

use crate::soc::timer::CPU_HZ;
use crate::soc::Soc;

/// What the phone takes.
const RATE: u32 = 48_000;

/// Brings mono sound, from -1 to 1 and at any rate, to 48 kHz.
#[derive(Default)]
pub struct Converter {
    last: f32,
    /// How far between two samples of the source the next one of ours is.
    between: f32,
}

impl Converter {
    pub fn convert(&mut self, sound: impl IntoIterator<Item = f32>, rate: u32) -> Vec<i16> {
        let step = rate as f32 / RATE as f32;
        let mut out = vec![];
        for next in sound {
            while self.between < 1.0 {
                let v = self.last + (next - self.last) * self.between;
                out.push((v * 32768.0) as i16);
                self.between += step;
            }
            self.between -= 1.0;
            self.last = next;
        }
        out
    }
}

/// A recording that is played to the microphone, from its start each time the phone begins to listen.
#[derive(Default)]
pub struct Clip {
    samples: Vec<i16>,
    /// When the phone began, and how much it has heard.
    began: Option<(u64, usize)>,
}

impl Clip {
    /// From mono samples at 48 kHz.
    pub fn new(samples: Vec<i16>) -> Clip {
        Clip { samples, began: None }
    }

    /// From a WAV file without compression.
    pub fn from_wav(file: &[u8]) -> Result<Clip, &'static str> {
        const DAMAGED: &str = "the WAV file is damaged";
        if file.get(..4) != Some(b"RIFF") || file.get(8..12) != Some(b"WAVE") {
            return Err("not a WAV file");
        }
        let half = |b: &[u8], at: usize| b.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let word = |b: &[u8], at: usize| b.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let mut rest = &file[12..];
        let mut format = None;
        while let (Some(name), Some(size)) = (rest.get(..4), word(rest, 4)) {
            // Programs that stream leave the size of the last part open.
            let end = (size as usize).saturating_add(8).min(rest.len());
            let part = &rest[8..end];
            if name == b"fmt " {
                let mut kind = half(part, 0).ok_or(DAMAGED)?;
                if kind == 0xfffe {
                    kind = half(part, 24).ok_or(DAMAGED)?;
                }
                let channels = half(part, 2).ok_or(DAMAGED)? as usize;
                let rate = word(part, 4).ok_or(DAMAGED)?;
                let bits = half(part, 14).ok_or(DAMAGED)?;
                format = Some((kind, channels, rate, bits));
            } else if name == b"data" {
                let (kind, channels, rate, bits) = format.ok_or(DAMAGED)?;
                if channels == 0 || !(1000..=768_000).contains(&rate) {
                    return Err(DAMAGED);
                }
                let sample: fn(&[u8]) -> f32 = match (kind, bits) {
                    (1, 8) => |b| (b[0] as f32 - 128.0) / 128.0,
                    (1, 16) => |b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
                    (1, 24) => |b| i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2147483648.0,
                    (1, 32) => |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2147483648.0,
                    (3, 32) => |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    _ => return Err("this kind of WAV file is not supported; use one without compression"),
                };
                let width = bits as usize / 8;
                let mono = part.chunks_exact(width * channels).map(|f| f.chunks_exact(width).map(sample).sum::<f32>() / channels as f32);
                return Ok(Clip::new(Converter::default().convert(mono, rate)));
            }
            rest = rest.get(end + (end & 1)..).unwrap_or_default();
        }
        Err(DAMAGED)
    }

    /// Let the phone hear what it is due. To be called often while it runs.
    pub fn play(&mut self, soc: &mut Soc) {
        if !soc.recording() {
            self.began = None;
            return;
        }
        let now = soc.cycles;
        let (began, heard) = self.began.get_or_insert((now, 0));
        let due = (now.saturating_sub(*began) / (CPU_HZ / RATE as u64)) as usize;
        let part = self.samples.get(*heard..due.min(self.samples.len())).unwrap_or_default();
        soc.hear(part);
        *heard = due.max(*heard);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(kind: u16, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
        let mut out = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x10\0\0\0".to_vec();
        out.extend(kind.to_le_bytes());
        out.extend(channels.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend([0; 6]);
        out.extend(bits.to_le_bytes());
        out.extend(b"data");
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    #[test]
    fn wav_files() {
        let samples = |file: &[u8]| Clip::from_wav(file).map(|c| c.samples);
        // Left and right are mixed; the first sample is silence, from which the converter starts.
        let stereo: Vec<u8> = [1000i16, 3000, -500, -1500].iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(samples(&wav(1, 2, 48_000, 16, &stereo)), Ok(vec![0, 2000]));
        assert_eq!(samples(&wav(1, 1, 24_000, 8, &[128, 192, 192])), Ok(vec![0, 0, 0, 8192, 16384, 16384]));
        assert_eq!(samples(&wav(1, 1, 48_000, 24, &[0, 0, 0x40, 0, 0, 0])), Ok(vec![0, 16384]));
        assert_eq!(samples(&wav(3, 1, 48_000, 32, &[0.5f32, 0.0].map(f32::to_le_bytes).concat())), Ok(vec![0, 16384]));
        assert_eq!(samples(&wav(1, 1, 96_000, 16, &[0; 1920])).map(|s| s.len()), Ok(480));
        for bad in [&wav(85, 2, 48_000, 0, &[0; 8]), &wav(1, 0, 48_000, 16, &[0; 8]), &b"RIFF"[..], &wav(1, 1, 48_000, 16, &[])[..50]] {
            assert!(samples(bad).is_err());
        }
    }

    #[test]
    fn conversion_does_not_care_about_pieces() {
        let sound: Vec<f32> = (0..441).map(|i| (i as f32 / 20.0).sin() / 2.0).collect();
        let whole = Converter::default().convert(sound.iter().copied(), 44_100);
        let mut converter = Converter::default();
        let pieces: Vec<i16> = sound.chunks(7).flat_map(|c| converter.convert(c.iter().copied(), 44_100)).collect();
        assert_eq!(whole, pieces);
        assert!((479..=481).contains(&whole.len()));
    }
}

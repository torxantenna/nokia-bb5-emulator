//! Plays the phone's sound on the default device, and listens to the default microphone.

use bb5_core::frontend::Speaker;
use bb5_core::microphone::Converter;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use std::sync::{Arc, Mutex};

type Shared = Arc<Mutex<Speaker>>;

pub struct Sound {
    speaker: Shared,
    /// Plays for as long as it exists.
    _stream: Stream,
}

impl Sound {
    pub fn open() -> Result<Sound, String> {
        let device = cpal::default_host().default_output_device().ok_or("no sound device")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        let speaker = Shared::default();
        let shared = speaker.clone();
        let stream = match config.sample_format() {
            SampleFormat::F32 => play::<f32>(&device, config.into(), shared),
            SampleFormat::I16 => play::<i16>(&device, config.into(), shared),
            SampleFormat::U16 => play::<u16>(&device, config.into(), shared),
            SampleFormat::I32 => play::<i32>(&device, config.into(), shared),
            SampleFormat::U8 => play::<u8>(&device, config.into(), shared),
            other => return Err(format!("sample format {other} is not supported")),
        }?;
        Ok(Sound { speaker, _stream: stream })
    }

    pub fn push(&self, sound: &[[i16; 2]]) {
        if let Ok(mut speaker) = self.speaker.lock() {
            speaker.push(sound);
        }
    }
}

/// The computer's microphone, which is in use for as long as this exists.
pub struct Microphone {
    /// Mono, at the device's rate.
    heard: Arc<Mutex<Vec<f32>>>,
    rate: u32,
    converter: Converter,
    _stream: Stream,
}

impl Microphone {
    pub fn open() -> Result<Microphone, String> {
        let device = cpal::default_host().default_input_device().ok_or("the computer has none")?;
        let config = device.default_input_config().map_err(|e| e.to_string())?;
        let heard = Arc::new(Mutex::new(Vec::new()));
        let shared = heard.clone();
        let rate = config.sample_rate();
        let stream = match config.sample_format() {
            SampleFormat::F32 => listen::<f32>(&device, config.into(), shared),
            SampleFormat::I16 => listen::<i16>(&device, config.into(), shared),
            SampleFormat::U16 => listen::<u16>(&device, config.into(), shared),
            SampleFormat::I32 => listen::<i32>(&device, config.into(), shared),
            SampleFormat::U8 => listen::<u8>(&device, config.into(), shared),
            other => return Err(format!("sample format {other} is not supported")),
        }?;
        Ok(Microphone { heard, rate, converter: Converter::default(), _stream: stream })
    }

    /// What was heard since the last call: 48 kHz, mono.
    pub fn take(&mut self) -> Vec<i16> {
        let heard = self.heard.lock().map(|mut h| std::mem::take(&mut *h)).unwrap_or_default();
        self.converter.convert(heard, self.rate)
    }
}

fn listen<T: SizedSample>(device: &cpal::Device, config: StreamConfig, heard: Arc<Mutex<Vec<f32>>>) -> Result<Stream, String>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let keep = move |sound: &[T], _: &cpal::InputCallbackInfo| {
        let Ok(mut heard) = heard.lock() else { return };
        heard.extend(sound.chunks_exact(channels).map(|f| f.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32));
    };
    let complain = |e: cpal::Error| eprintln!("bb5-desktop: microphone: {e}");
    let stream = device.build_input_stream(config, keep, complain, None).map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn play<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: StreamConfig, speaker: Shared) -> Result<Stream, String> {
    let (rate, channels) = (config.sample_rate, config.channels as usize);
    let fill = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
        let Ok(mut speaker) = speaker.lock() else { return };
        for frame in out.chunks_mut(channels) {
            let [left, right] = speaker.next(rate);
            match frame {
                [one] => *one = T::from_sample((left + right) / 2.0),
                [l, r, rest @ ..] => {
                    (*l, *r) = (T::from_sample(left), T::from_sample(right));
                    rest.fill(T::from_sample(0.0));
                }
                [] => {}
            }
        }
    };
    let complain = |e: cpal::Error| eprintln!("bb5-desktop: sound: {e}");
    let stream = device.build_output_stream(config, fill, complain, None).map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

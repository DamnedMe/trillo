//! Voice messages and short sounds: a compact encoding (always available)
//! and, with the `sound` feature, recording from the microphone and
//! playback on the speakers.
//!
//! Voice is kept as 16 kHz mono and stored as IMA ADPCM: four bits per
//! sample, 8 kB per second, clear enough for speech and simple enough to
//! need no codec library. A minute of voice is under half a megabyte.

/// Sample rate of voice messages.
pub const RATE: u32 = 16_000;
/// Longest voice message, in seconds.
pub const MAX_SECONDS: u32 = 300;
/// Bars in the waveform drawn in a voice bubble.
pub const WAVEFORM_BARS: usize = 36;

const MAGIC: &[u8; 4] = b"TRV1";
/// Samples per block; each block restarts the ADPCM state, so a damaged
/// block does not spoil the rest.
const BLOCK: usize = 1024;

#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    #[error("nessun microfono disponibile")]
    NoInput,
    #[error("nessun altoparlante disponibile")]
    NoOutput,
    #[error("audio: {0}")]
    Device(String),
    #[error("messaggio vocale non leggibile")]
    Invalid,
}

// ---- encoding ---------------------------------------------------------------

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX_ADJUST: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

#[derive(Clone, Copy)]
struct Adpcm {
    predictor: i32,
    index: i32,
}

impl Adpcm {
    fn decode(&mut self, nibble: u8) -> i16 {
        let step = STEPS[self.index as usize];
        let mut diff = step >> 3;
        if nibble & 4 != 0 {
            diff += step;
        }
        if nibble & 2 != 0 {
            diff += step >> 1;
        }
        if nibble & 1 != 0 {
            diff += step >> 2;
        }
        if nibble & 8 != 0 {
            self.predictor -= diff;
        } else {
            self.predictor += diff;
        }
        self.predictor = self.predictor.clamp(-32768, 32767);
        self.index = (self.index + INDEX_ADJUST[(nibble & 7) as usize]).clamp(0, 88);
        self.predictor as i16
    }

    fn encode(&mut self, sample: i16) -> u8 {
        let step = STEPS[self.index as usize];
        let mut diff = sample as i32 - self.predictor;
        let mut nibble = 0u8;
        if diff < 0 {
            nibble = 8;
            diff = -diff;
        }
        let mut threshold = step;
        for bit in [4u8, 2, 1] {
            if diff >= threshold {
                nibble |= bit;
                diff -= threshold;
            }
            threshold >>= 1;
        }
        // Track exactly what the decoder will reconstruct.
        self.decode(nibble);
        nibble
    }
}

/// Encodes 16 kHz mono samples.
pub fn encode(pcm: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + pcm.len() / 2 + pcm.len() / BLOCK * 4 + 8);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    for block in pcm.chunks(BLOCK) {
        let mut state = Adpcm {
            predictor: block[0] as i32,
            index: 0,
        };
        // Start from a step that suits the block, not the smallest one.
        let peak = block
            .iter()
            .take(16)
            .map(|s| (*s as i32).abs())
            .max()
            .unwrap_or(0);
        while state.index < 40 && STEPS[state.index as usize] < peak / 4 {
            state.index += 1;
        }
        out.extend_from_slice(&block[0].to_le_bytes());
        out.push(state.index as u8);
        out.push(0);
        for pair in block[1..].chunks(2) {
            let low = state.encode(pair[0]);
            let high = pair.get(1).map(|s| state.encode(*s)).unwrap_or(0);
            out.push(low | (high << 4));
        }
    }
    out
}

/// Decodes what [`encode`] made, back to 16 kHz mono samples.
pub fn decode(data: &[u8]) -> Result<Vec<i16>, VoiceError> {
    if data.len() < 12 || &data[..4] != MAGIC {
        return Err(VoiceError::Invalid);
    }
    let rate = u32::from_le_bytes(data[4..8].try_into().unwrap());
    let count = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
    if rate != RATE || count > (MAX_SECONDS as usize + 5) * RATE as usize {
        return Err(VoiceError::Invalid);
    }
    let mut pcm = Vec::with_capacity(count);
    let mut rest = &data[12..];
    while pcm.len() < count {
        let samples = (count - pcm.len()).min(BLOCK);
        let bytes = 4 + samples / 2;
        if rest.len() < bytes {
            return Err(VoiceError::Invalid);
        }
        let first = i16::from_le_bytes([rest[0], rest[1]]);
        let mut state = Adpcm {
            predictor: first as i32,
            index: (rest[2] as i32).min(88),
        };
        pcm.push(first);
        let mut left = samples - 1;
        for byte in &rest[4..bytes] {
            for nibble in [byte & 0x0f, byte >> 4] {
                if left > 0 {
                    pcm.push(state.decode(nibble));
                    left -= 1;
                }
            }
        }
        rest = &rest[bytes..];
    }
    Ok(pcm)
}

/// Length of a recording in milliseconds.
pub fn duration_ms(pcm: &[i16]) -> u32 {
    (pcm.len() as u64 * 1000 / RATE as u64) as u32
}

/// Loudness per bar (0 to 255, the loudest bar is 255), for the bubble.
pub fn waveform(pcm: &[i16], bars: usize) -> Vec<u8> {
    if pcm.is_empty() || bars == 0 {
        return vec![0; bars];
    }
    let per_bar = pcm.len().div_ceil(bars);
    let levels: Vec<f32> = (0..bars)
        .map(|i| {
            let part = pcm.get(i * per_bar..((i + 1) * per_bar).min(pcm.len()));
            let part = part.unwrap_or(&[]);
            if part.is_empty() {
                return 0.0;
            }
            let sum: f64 = part.iter().map(|s| (*s as f64).powi(2)).sum();
            (sum / part.len() as f64).sqrt() as f32
        })
        .collect();
    let max = levels.iter().cloned().fold(1.0f32, f32::max);
    levels
        .iter()
        .map(|l| ((l / max).sqrt() * 255.0).round() as u8)
        .collect()
}

/// A standard WAV file, for saving a voice message outside Trillo.
pub fn to_wav(pcm: &[i16]) -> Vec<u8> {
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + pcm.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// The trillo sound: a short bird-like trill, two quick rising chirps.
pub fn trill() -> Vec<i16> {
    let rate = RATE as f32;
    let mut out = vec![];
    for (start, from, to) in [(0.0f32, 1900.0f32, 2600.0f32), (0.16, 2100.0, 3000.0)] {
        let len = (0.13 * rate) as usize;
        let offset = (start * rate) as usize;
        if out.len() < offset + len {
            out.resize(offset + len, 0.0f32);
        }
        let mut phase = 0.0f32;
        for i in 0..len {
            let t = i as f32 / len as f32;
            // Rising pitch with a fast vibrato: the "trillo".
            let freq = from + (to - from) * t + 120.0 * (t * 60.0).sin();
            phase += std::f32::consts::TAU * freq / rate;
            let envelope = (t * 12.0).min(1.0) * (1.0 - t).powf(1.6);
            out[offset + i] += 0.32 * envelope * (phase.sin() + 0.25 * (2.0 * phase).sin());
        }
    }
    out.iter().map(|s| (s * 32767.0) as i16).collect()
}

// ---- devices ----------------------------------------------------------------

#[cfg(feature = "sound")]
pub use devices::{Player, Recorder};

#[cfg(feature = "sound")]
mod devices {
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample, Stream};

    use super::{MAX_SECONDS, RATE, VoiceError};

    fn device_error(e: impl std::fmt::Display) -> VoiceError {
        VoiceError::Device(e.to_string())
    }

    /// Turns device audio (any rate, any channels) into 16 kHz mono by
    /// averaging the samples that fall into each output sample.
    struct Downsampler {
        ratio: f64,
        phase: f64,
        sum: f32,
        n: u32,
    }

    impl Downsampler {
        fn push(&mut self, sample: f32, out: &mut Vec<i16>) {
            self.sum += sample;
            self.n += 1;
            self.phase += 1.0;
            if self.phase >= self.ratio {
                self.phase -= self.ratio;
                let v = self.sum / self.n as f32;
                out.push((v.clamp(-1.0, 1.0) * 32767.0) as i16);
                self.sum = 0.0;
                self.n = 0;
            }
        }
    }

    struct Capture {
        pcm: Vec<i16>,
        down: Downsampler,
    }

    /// Records from the default microphone until stopped.
    pub struct Recorder {
        _stream: Stream,
        capture: Arc<Mutex<Capture>>,
        level: Arc<AtomicU32>,
    }

    impl Recorder {
        pub fn start() -> Result<Self, VoiceError> {
            let device = cpal::default_host()
                .default_input_device()
                .ok_or(VoiceError::NoInput)?;
            let supported = device.default_input_config().map_err(|e| {
                tracing::warn!("microfono: {e}");
                VoiceError::NoInput
            })?;
            let format = supported.sample_format();
            let config = supported.config();
            let channels = config.channels.max(1) as usize;
            let capture = Arc::new(Mutex::new(Capture {
                pcm: Vec::with_capacity(RATE as usize * 30),
                down: Downsampler {
                    ratio: config.sample_rate as f64 / RATE as f64,
                    phase: 0.0,
                    sum: 0.0,
                    n: 0,
                },
            }));
            let level = Arc::new(AtomicU32::new(0));
            let stream = match format {
                SampleFormat::F32 => {
                    build_input::<f32>(&device, config, channels, &capture, &level)
                }
                SampleFormat::I16 => {
                    build_input::<i16>(&device, config, channels, &capture, &level)
                }
                SampleFormat::U16 => {
                    build_input::<u16>(&device, config, channels, &capture, &level)
                }
                SampleFormat::I32 => {
                    build_input::<i32>(&device, config, channels, &capture, &level)
                }
                other => return Err(VoiceError::Device(format!("formato {other} non gestito"))),
            }
            .map_err(|e| {
                tracing::warn!("microfono: {e}");
                VoiceError::NoInput
            })?;
            stream.play().map_err(device_error)?;
            Ok(Self {
                _stream: stream,
                capture,
                level,
            })
        }

        /// Loudness of the last few milliseconds, 0 to 1.
        pub fn level(&self) -> f32 {
            f32::from_bits(self.level.load(Ordering::Relaxed))
        }

        pub fn elapsed_ms(&self) -> u32 {
            let samples = self.capture.lock().map(|c| c.pcm.len()).unwrap_or(0);
            (samples as u64 * 1000 / RATE as u64) as u32
        }

        /// Stops and returns 16 kHz mono samples.
        pub fn stop(self) -> Vec<i16> {
            let Recorder {
                _stream, capture, ..
            } = self;
            drop(_stream);
            capture
                .lock()
                .map(|mut c| std::mem::take(&mut c.pcm))
                .unwrap_or_default()
        }
    }

    fn build_input<T>(
        device: &cpal::Device,
        config: cpal::StreamConfig,
        channels: usize,
        capture: &Arc<Mutex<Capture>>,
        level: &Arc<AtomicU32>,
    ) -> Result<Stream, VoiceError>
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        let capture = capture.clone();
        let level = level.clone();
        let max = (MAX_SECONDS * RATE) as usize;
        device
            .build_input_stream::<T, _, _>(
                config,
                move |data: &[T], _| {
                    let Ok(mut c) = capture.lock() else { return };
                    if c.pcm.len() >= max {
                        return;
                    }
                    let mut peak = 0.0f32;
                    let Capture { pcm, down } = &mut *c;
                    for frame in data.chunks(channels) {
                        let v = frame.iter().map(|s| s.to_sample::<f32>()).sum::<f32>()
                            / frame.len() as f32;
                        peak = peak.max(v.abs());
                        down.push(v, pcm);
                    }
                    let old = f32::from_bits(level.load(Ordering::Relaxed));
                    // Rise at once, fall slowly: a calm meter.
                    let new = peak.max(old * 0.85);
                    level.store(new.to_bits(), Ordering::Relaxed);
                },
                |e| tracing::warn!("microfono: {e}"),
                None,
            )
            .map_err(device_error)
    }

    struct Playback {
        pcm: Arc<Vec<i16>>,
        /// Position in 16 kHz samples, as f64 bits.
        pos: AtomicU64,
        done: AtomicBool,
        volume: f32,
    }

    /// Plays 16 kHz mono samples on the default speakers.
    pub struct Player {
        _stream: Stream,
        state: Arc<Playback>,
    }

    impl Player {
        pub fn play(pcm: Arc<Vec<i16>>, from_ms: u32, volume: f32) -> Result<Self, VoiceError> {
            let device = cpal::default_host()
                .default_output_device()
                .ok_or(VoiceError::NoOutput)?;
            let supported = device.default_output_config().map_err(|e| {
                tracing::warn!("altoparlanti: {e}");
                VoiceError::NoOutput
            })?;
            let format = supported.sample_format();
            let config = supported.config();
            let start = (from_ms as f64 * RATE as f64 / 1000.0).min(pcm.len() as f64);
            let state = Arc::new(Playback {
                pcm,
                pos: AtomicU64::new(start.to_bits()),
                done: AtomicBool::new(false),
                volume,
            });
            let stream = match format {
                SampleFormat::F32 => build_output::<f32>(&device, config, &state),
                SampleFormat::I16 => build_output::<i16>(&device, config, &state),
                SampleFormat::U16 => build_output::<u16>(&device, config, &state),
                SampleFormat::I32 => build_output::<i32>(&device, config, &state),
                other => return Err(VoiceError::Device(format!("formato {other} non gestito"))),
            }
            .map_err(|e| {
                tracing::warn!("altoparlanti: {e}");
                VoiceError::NoOutput
            })?;
            stream.play().map_err(device_error)?;
            Ok(Self {
                _stream: stream,
                state,
            })
        }

        pub fn position_ms(&self) -> u32 {
            let pos = f64::from_bits(self.state.pos.load(Ordering::Relaxed));
            (pos * 1000.0 / RATE as f64) as u32
        }

        pub fn finished(&self) -> bool {
            self.state.done.load(Ordering::Relaxed)
        }
    }

    fn build_output<T>(
        device: &cpal::Device,
        config: cpal::StreamConfig,
        state: &Arc<Playback>,
    ) -> Result<Stream, VoiceError>
    where
        T: SizedSample + FromSample<f32>,
    {
        let state = state.clone();
        let channels = config.channels.max(1) as usize;
        let step = RATE as f64 / config.sample_rate as f64;
        device
            .build_output_stream::<T, _, _>(
                config,
                move |data: &mut [T], _| {
                    let pcm = &state.pcm;
                    let mut pos = f64::from_bits(state.pos.load(Ordering::Relaxed));
                    for frame in data.chunks_mut(channels) {
                        let i = pos as usize;
                        let v = if i + 1 < pcm.len() {
                            // Linear interpolation between neighbours.
                            let t = (pos - i as f64) as f32;
                            (pcm[i] as f32 * (1.0 - t) + pcm[i + 1] as f32 * t) / 32768.0
                        } else {
                            state.done.store(true, Ordering::Relaxed);
                            0.0
                        };
                        let sample = T::from_sample(v * state.volume);
                        for out in frame.iter_mut() {
                            *out = sample;
                        }
                        pos = (pos + step).min(pcm.len() as f64);
                    }
                    state.pos.store(pos.to_bits(), Ordering::Relaxed);
                },
                |e| tracing::warn!("altoparlanti: {e}"),
                None,
            )
            .map_err(device_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f32) -> Vec<i16> {
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                ((t * 440.0 * std::f32::consts::TAU).sin() * 12000.0
                    + (t * 1300.0 * std::f32::consts::TAU).sin() * 4000.0) as i16
            })
            .collect()
    }

    #[test]
    fn encoding_round_trip_keeps_the_sound() {
        let pcm = tone(1.3);
        let data = encode(&pcm);
        // Four bits per sample plus small headers.
        assert!(data.len() < pcm.len() / 2 + 200, "{}", data.len());
        let back = decode(&data).unwrap();
        assert_eq!(back.len(), pcm.len());
        let err: f64 = pcm
            .iter()
            .zip(&back)
            .map(|(a, b)| (*a as f64 - *b as f64).powi(2))
            .sum::<f64>()
            / pcm.len() as f64;
        let signal: f64 = pcm.iter().map(|a| (*a as f64).powi(2)).sum::<f64>() / pcm.len() as f64;
        let snr = 10.0 * (signal / err).log10();
        assert!(snr > 20.0, "rapporto segnale/rumore {snr:.1} dB");
    }

    #[test]
    fn odd_lengths_and_damage() {
        for n in [0usize, 1, 2, 1023, 1024, 1025, 3001] {
            let pcm: Vec<i16> = (0..n).map(|i| (i as i16).wrapping_mul(37)).collect();
            assert_eq!(decode(&encode(&pcm)).unwrap().len(), n);
        }
        let data = encode(&tone(0.5));
        assert!(decode(&data[..data.len() - 10]).is_err());
        assert!(decode(b"nope").is_err());
    }

    #[test]
    fn waveform_and_wav() {
        let mut pcm = vec![0i16; RATE as usize];
        pcm.extend(tone(1.0));
        let bars = waveform(&pcm, 10);
        assert_eq!(bars.len(), 10);
        assert!(bars[0] < 10 && bars[9] > 200, "{bars:?}");
        assert_eq!(duration_ms(&pcm), 2000);
        let wav = to_wav(&pcm);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + pcm.len() * 2);
        assert!(!trill().is_empty());
    }
}

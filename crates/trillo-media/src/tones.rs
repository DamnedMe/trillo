//! The built-in sounds: five for notifications (the trillo, a reminder)
//! and five ringtones for calls. All are made here from sine waves, at the
//! voice rate, so they weigh nothing and need no files or licences.
//!
//! "Chip" is the original trillo sound and the default of both lists.

use crate::voice::{RATE, trill};

/// One choice in a list: the id kept in the settings and the name shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tone {
    pub id: &'static str,
    pub name: &'static str,
}

/// The notification sounds, the default first.
pub const NOTIFICATIONS: [Tone; 5] = [
    Tone {
        id: "chip",
        name: "Chip",
    },
    Tone {
        id: "goccia",
        name: "Goccia",
    },
    Tone {
        id: "campanella",
        name: "Campanella",
    },
    Tone {
        id: "bolla",
        name: "Bolla",
    },
    Tone {
        id: "cristallo",
        name: "Cristallo",
    },
];

/// The ringtones, the default first.
pub const RINGTONES: [Tone; 5] = [
    Tone {
        id: "chip",
        name: "Chip",
    },
    Tone {
        id: "classico",
        name: "Classico",
    },
    Tone {
        id: "marimba",
        name: "Marimba",
    },
    Tone {
        id: "arpa",
        name: "Arpa",
    },
    Tone {
        id: "morbido",
        name: "Morbido",
    },
];

/// How many times a ringtone repeats for one incoming call.
pub const RINGS: usize = 4;

/// The notification sound with this id (an unknown id gives "Chip").
pub fn notification(id: &str) -> Vec<i16> {
    let mut s = Sound::default();
    match id {
        "goccia" => {
            // A water drop: a quick fall in pitch, then a softer echo.
            s.sweep(0.0, 0.11, 1400.0, 520.0, 0.55);
            s.sweep(0.16, 0.08, 1100.0, 600.0, 0.18);
        }
        "campanella" => {
            // A small bell: a struck note with inharmonic partials.
            s.bell(0.0, 1.2, 1318.5, 0.38);
        }
        "bolla" => {
            // Two bubbles popping up.
            s.sweep(0.0, 0.07, 380.0, 950.0, 0.5);
            s.sweep(0.1, 0.08, 520.0, 1300.0, 0.45);
        }
        "cristallo" => {
            // A glassy rising arpeggio: E6, B6, E7 overlapping.
            for (i, f) in [1318.5, 1975.5, 2637.0].into_iter().enumerate() {
                s.pluck(i as f32 * 0.07, 0.6, f, 0.22, 7.0);
            }
        }
        _ => return trill(),
    }
    s.finish()
}

/// One ring of the ringtone with this id, silence after it included, so
/// that repeating it makes the whole ringing (an unknown id gives "Chip").
pub fn ring(id: &str) -> Vec<i16> {
    let mut s = Sound::default();
    match id {
        "classico" => {
            // A desk phone: two warbling bursts.
            for start in [0.0, 0.5] {
                s.warble(start, 0.38, 0.2);
            }
            s.silence_until(2.6);
        }
        "marimba" => {
            // A short, cheerful wooden melody.
            let notes = [
                (0.0, 784.0),
                (0.15, 988.0),
                (0.3, 1175.0),
                (0.45, 988.0),
                (0.6, 1568.0),
            ];
            for (at, f) in notes {
                s.pluck(at, 0.45, f, 0.4, 9.0);
            }
            s.silence_until(2.4);
        }
        "arpa" => {
            // A harp glissando up a pentatonic scale.
            let notes = [523.3, 587.3, 659.3, 784.0, 880.0, 1046.5, 1174.7, 1318.5];
            for (i, f) in notes.into_iter().enumerate() {
                s.pluck(i as f32 * 0.075, 0.9, f, 0.24, 4.0);
            }
            s.silence_until(2.6);
        }
        "morbido" => {
            // Two soft swelling notes, like a calm doorbell.
            s.pad(0.0, 0.7, 659.3, 0.32);
            s.pad(0.55, 0.9, 523.3, 0.32);
            s.silence_until(2.8);
        }
        _ => {
            // The trillo sound twice, a beat apart.
            let chip = trill();
            let gap = (0.42 * RATE as f32) as usize;
            let mut out = chip.clone();
            out.resize(gap, 0);
            out.extend_from_slice(&chip);
            out.resize((2.2 * RATE as f32) as usize, 0);
            return out;
        }
    }
    s.finish()
}

/// The whole ringing of one incoming call.
pub fn ringing(id: &str) -> Vec<i16> {
    ring(id).repeat(RINGS)
}

/// A buffer that sounds are mixed into, in seconds.
#[derive(Default)]
struct Sound {
    out: Vec<f32>,
}

impl Sound {
    fn span(&mut self, start: f32, seconds: f32) -> (usize, usize) {
        let offset = (start * RATE as f32) as usize;
        let len = (seconds * RATE as f32) as usize;
        if self.out.len() < offset + len {
            self.out.resize(offset + len, 0.0);
        }
        (offset, len)
    }

    fn silence_until(&mut self, seconds: f32) {
        let len = (seconds * RATE as f32) as usize;
        if self.out.len() < len {
            self.out.resize(len, 0.0);
        }
    }

    /// A tone gliding from one pitch to another, with a quick attack.
    fn sweep(&mut self, start: f32, seconds: f32, from: f32, to: f32, gain: f32) {
        let (offset, len) = self.span(start, seconds);
        let mut phase = 0.0f32;
        for i in 0..len {
            let t = i as f32 / len as f32;
            let freq = from * (to / from).powf(t);
            phase += std::f32::consts::TAU * freq / RATE as f32;
            let envelope = (t * 25.0).min(1.0) * (1.0 - t).powf(1.8);
            self.out[offset + i] += gain * envelope * phase.sin();
        }
    }

    /// A plucked note: instant attack, exponential decay (`decay` per second).
    fn pluck(&mut self, start: f32, seconds: f32, freq: f32, gain: f32, decay: f32) {
        let (offset, len) = self.span(start, seconds);
        for i in 0..len {
            let time = i as f32 / RATE as f32;
            let phase = std::f32::consts::TAU * freq * time;
            let attack = (time * 400.0).min(1.0);
            let envelope = attack * (-decay * time).exp() * (1.0 - i as f32 / len as f32);
            self.out[offset + i] += gain
                * envelope
                * (phase.sin() + 0.3 * (2.0 * phase).sin() * (-3.0 * decay * time).exp());
        }
    }

    /// A bell: partials at the classic inharmonic ratios, the high ones dying first.
    fn bell(&mut self, start: f32, seconds: f32, freq: f32, gain: f32) {
        let (offset, len) = self.span(start, seconds);
        let partials = [
            (1.0, 1.0, 3.0),
            (2.76, 0.45, 5.0),
            (5.4, 0.25, 8.0),
            (0.5, 0.3, 2.5),
        ];
        for i in 0..len {
            let time = i as f32 / RATE as f32;
            let attack = (time * 500.0).min(1.0);
            let tail = 1.0 - i as f32 / len as f32;
            let mut v = 0.0;
            for (ratio, level, decay) in partials {
                let f = freq * ratio;
                if f < RATE as f32 / 2.0 {
                    v += level * (std::f32::consts::TAU * f * time).sin() * (-decay * time).exp();
                }
            }
            self.out[offset + i] += gain * attack * tail * v;
        }
    }

    /// The old telephone ring: two close tones switched at 20 Hz.
    fn warble(&mut self, start: f32, seconds: f32, gain: f32) {
        let (offset, len) = self.span(start, seconds);
        for i in 0..len {
            let time = i as f32 / RATE as f32;
            let t = i as f32 / len as f32;
            let high = (std::f32::consts::TAU * 20.0 * time).sin() > 0.0;
            let f = if high { 1046.5 } else { 880.0 };
            let envelope = (t * 30.0).min(1.0) * ((1.0 - t) * 30.0).min(1.0);
            let phase = std::f32::consts::TAU * f * time;
            self.out[offset + i] += gain * envelope * (phase.sin() + 0.2 * (3.0 * phase).sin());
        }
    }

    /// A soft note that swells and fades.
    fn pad(&mut self, start: f32, seconds: f32, freq: f32, gain: f32) {
        let (offset, len) = self.span(start, seconds);
        for i in 0..len {
            let time = i as f32 / RATE as f32;
            let t = i as f32 / len as f32;
            let envelope = (std::f32::consts::PI * t).sin().powf(1.5);
            let phase = std::f32::consts::TAU * freq * time;
            let v = phase.sin() + 0.35 * (2.0 * phase).sin() + 0.12 * (3.0 * phase).sin();
            self.out[offset + i] += gain * envelope * v;
        }
    }

    fn finish(self) -> Vec<i16> {
        self.out
            .iter()
            .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_audible_short_and_unclipped() {
        for tone in NOTIFICATIONS {
            let pcm = notification(tone.id);
            let seconds = pcm.len() as f32 / RATE as f32;
            assert!((0.1..=1.5).contains(&seconds), "{}: {seconds}s", tone.id);
            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!(peak > 3000 && peak < 32767, "{}: peak {peak}", tone.id);
        }
        for tone in RINGTONES {
            let pcm = ring(tone.id);
            let seconds = pcm.len() as f32 / RATE as f32;
            assert!((1.5..=3.0).contains(&seconds), "{}: {seconds}s", tone.id);
            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!(peak > 3000 && peak < 32767, "{}: peak {peak}", tone.id);
            assert_eq!(ringing(tone.id).len(), pcm.len() * RINGS);
        }
    }

    #[test]
    fn chip_is_the_trillo_and_unknown_ids_fall_back_to_it() {
        assert_eq!(notification("chip"), trill());
        assert_eq!(notification("non-esiste"), trill());
        assert_eq!(ring("non-esiste"), ring("chip"));
    }
}

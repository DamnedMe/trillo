//! Voice in the chat window: recording from a composer, playing from a
//! bubble, and the trillo sound.
//!
//! The microphone and speaker streams live on the UI thread (they are not
//! `Send` everywhere); a timer feeds the meters and progress bars through
//! the `VoiceState` global, so message rows are never rebuilt while audio
//! plays.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, VecModel};
use trillo_core::content::FileRef;
use trillo_media::voice;

use crate::{MainWindow, VoiceState};

/// Bars in the live meter while recording.
const METER_BARS: usize = 28;
/// Decoded voice messages kept in memory.
const CACHE: usize = 12;
/// Recordings shorter than this are dropped.
const MIN_MS: u32 = 600;

/// A finished recording, ready to send.
pub struct Recorded {
    pub chat: String,
    pub data: Vec<u8>,
    pub duration_ms: u32,
    pub waveform: Vec<u8>,
}

pub struct Voice {
    #[cfg(feature = "sound")]
    recording: Option<(usize, String, voice::Recorder)>,
    #[cfg(feature = "sound")]
    playing: Option<Playing>,
    #[cfg(feature = "sound")]
    effect: Option<voice::Player>,
    /// Where each message was paused, to resume from there.
    paused: HashMap<String, u32>,
    cache: Vec<(String, Arc<Vec<i16>>)>,
    /// A message waiting for its download: id, blob, length.
    waiting: Option<(String, String, u32)>,
    meter: Rc<VecModel<f32>>,
    timer: slint::Timer,
}

#[cfg(feature = "sound")]
struct Playing {
    id: String,
    duration_ms: u32,
    player: voice::Player,
}

impl Voice {
    pub fn new(window: &MainWindow) -> Self {
        let meter = Rc::new(VecModel::from(vec![0.0f32; METER_BARS]));
        window
            .global::<VoiceState>()
            .set_meter(ModelRc::from(meter.clone()));
        Self {
            #[cfg(feature = "sound")]
            recording: None,
            #[cfg(feature = "sound")]
            playing: None,
            #[cfg(feature = "sound")]
            effect: None,
            paused: HashMap::new(),
            cache: vec![],
            waiting: None,
            meter,
            timer: slint::Timer::default(),
        }
    }

    // ---- recording ----------------------------------------------------------

    /// Starts recording for the composer of `pane`.
    pub fn record(&mut self, window: &MainWindow, pane: usize, chat: &str) -> Result<(), String> {
        #[cfg(feature = "sound")]
        {
            self.stop_playing(window);
            let recorder = voice::Recorder::start().map_err(|e| e.to_string())?;
            self.recording = Some((pane, chat.to_string(), recorder));
            let state = window.global::<VoiceState>();
            state.set_recording_pane(pane as i32);
            state.set_elapsed("0:00".into());
            for i in 0..self.meter.row_count() {
                self.meter.set_row_data(i, 0.0);
            }
            self.run_timer();
            Ok(())
        }
        #[cfg(not(feature = "sound"))]
        {
            let _ = (window, pane, chat);
            Err("i messaggi vocali non sono inclusi in questa versione".into())
        }
    }

    /// Stops recording; with `send`, returns the encoded message.
    pub fn stop_recording(&mut self, window: &MainWindow, send: bool) -> Option<Recorded> {
        window.global::<VoiceState>().set_recording_pane(-1);
        #[cfg(feature = "sound")]
        {
            let (_, chat, recorder) = self.recording.take()?;
            let pcm = recorder.stop();
            let duration_ms = voice::duration_ms(&pcm);
            if !send || duration_ms < MIN_MS {
                return None;
            }
            Some(Recorded {
                chat,
                data: voice::encode(&pcm),
                duration_ms,
                waveform: voice::waveform(&pcm, voice::WAVEFORM_BARS),
            })
        }
        #[cfg(not(feature = "sound"))]
        {
            let _ = send;
            None
        }
    }

    /// The pane recording now, if any.
    pub fn recording_pane(&self) -> Option<usize> {
        #[cfg(feature = "sound")]
        return self.recording.as_ref().map(|(p, _, _)| *p);
        #[cfg(not(feature = "sound"))]
        None
    }

    // ---- playing --------------------------------------------------------------

    /// Play or pause a voice message. Returns a file to download first.
    pub fn toggle(
        &mut self,
        window: &MainWindow,
        id: &str,
        file: &FileRef,
        duration_ms: u32,
    ) -> Result<Option<FileRef>, String> {
        #[cfg(feature = "sound")]
        {
            if self.playing.as_ref().is_some_and(|p| p.id == id) {
                let position = self.stop_playing(window);
                self.paused.insert(id.to_string(), position);
                return Ok(None);
            }
            self.stop_playing(window);
            if let Some(pcm) = self.cached(&file.blob) {
                let from = self.paused.remove(id).unwrap_or(0);
                if let Err(e) = self.start(window, id, pcm, duration_ms, from) {
                    self.stop_playing(window);
                    return Err(e);
                }
                return Ok(None);
            }
            self.waiting = Some((id.to_string(), file.blob.clone(), duration_ms));
            let state = window.global::<VoiceState>();
            state.set_playing_id(id.into());
            state.set_progress(0.0);
            state.set_position("…".into());
            Ok(Some(file.clone()))
        }
        #[cfg(not(feature = "sound"))]
        {
            let _ = (window, id, file, duration_ms);
            Err("l'audio non è incluso in questa versione".into())
        }
    }

    /// A downloaded voice message arrived.
    pub fn loaded(&mut self, window: &MainWindow, blob: &str, data: &[u8]) -> Result<(), String> {
        let pcm = Arc::new(voice::decode(data).map_err(|e| e.to_string())?);
        self.cache.retain(|(b, _)| b != blob);
        self.cache.push((blob.to_string(), pcm.clone()));
        if self.cache.len() > CACHE {
            self.cache.remove(0);
        }
        if let Some((id, wanted, duration_ms)) = self.waiting.take() {
            if wanted == blob {
                #[cfg(feature = "sound")]
                if let Err(e) = self.start(window, &id, pcm, duration_ms, 0) {
                    self.stop_playing(window);
                    return Err(e);
                }
                #[cfg(not(feature = "sound"))]
                let _ = (window, id, duration_ms);
            } else {
                self.waiting = Some((id, wanted, duration_ms));
            }
        }
        Ok(())
    }

    /// Jumps within the message playing (or paused) now.
    pub fn seek(
        &mut self,
        window: &MainWindow,
        id: &str,
        blob: &str,
        duration_ms: u32,
        fraction: f32,
    ) {
        let at = (duration_ms as f32 * fraction.clamp(0.0, 1.0)) as u32;
        #[cfg(feature = "sound")]
        {
            let playing = self.playing.as_ref().is_some_and(|p| p.id == id);
            if let Some(pcm) = self.cached(blob)
                && playing
            {
                self.stop_playing(window);
                let _ = self.start(window, id, pcm, duration_ms, at);
                return;
            }
        }
        let _ = (window, blob);
        self.paused.insert(id.to_string(), at);
    }

    /// A short sound (notification, ringing, a preview), in place of the
    /// one playing.
    pub fn effect(&mut self, pcm: Vec<i16>) {
        #[cfg(feature = "sound")]
        {
            self.effect = None;
            match voice::Player::play(Arc::new(pcm), 0, 0.8) {
                Ok(p) => {
                    self.effect = Some(p);
                    // The timer closes the speakers once the sound is over: an
                    // open output keeps the sound card (and a CPU core) awake.
                    self.run_timer();
                }
                Err(e) => tracing::warn!("suono: {e}"),
            }
        }
        #[cfg(not(feature = "sound"))]
        let _ = pcm;
    }

    /// Stops the ringing (the call was answered).
    pub fn stop_effect(&mut self) {
        #[cfg(feature = "sound")]
        {
            self.effect = None;
        }
    }

    fn cached(&self, blob: &str) -> Option<Arc<Vec<i16>>> {
        self.cache
            .iter()
            .find(|(b, _)| b == blob)
            .map(|(_, p)| p.clone())
    }

    #[cfg(feature = "sound")]
    fn start(
        &mut self,
        window: &MainWindow,
        id: &str,
        pcm: Arc<Vec<i16>>,
        duration_ms: u32,
        from: u32,
    ) -> Result<(), String> {
        let from = if from + 300 >= duration_ms { 0 } else { from };
        let player = voice::Player::play(pcm, from, 1.0).map_err(|e| e.to_string())?;
        self.playing = Some(Playing {
            id: id.to_string(),
            duration_ms: duration_ms.max(1),
            player,
        });
        window.global::<VoiceState>().set_playing_id(id.into());
        self.run_timer();
        Ok(())
    }

    /// Stops playback; returns where it was.
    fn stop_playing(&mut self, window: &MainWindow) -> u32 {
        self.waiting = None;
        let state = window.global::<VoiceState>();
        state.set_playing_id("".into());
        state.set_progress(0.0);
        #[cfg(feature = "sound")]
        if let Some(p) = self.playing.take() {
            return p.player.position_ms();
        }
        0
    }

    fn run_timer(&self) {
        if self.timer.running() {
            return;
        }
        self.timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(40),
            || {
                crate::chat::voice_tick();
            },
        );
    }

    /// Called by the timer: meters, progress, end of playback.
    pub fn tick(&mut self, window: &MainWindow) {
        let state = window.global::<VoiceState>();
        let mut busy = false;
        #[cfg(feature = "sound")]
        {
            if let Some((_, _, recorder)) = &self.recording {
                busy = true;
                let level = recorder.level().min(1.0).sqrt();
                // Scroll the meter left and add the newest level.
                let n = self.meter.row_count();
                for i in 1..n {
                    let v = self.meter.row_data(i).unwrap_or(0.0);
                    self.meter.set_row_data(i - 1, v);
                }
                if n > 0 {
                    self.meter.set_row_data(n - 1, level);
                }
                state.set_elapsed(mmss(recorder.elapsed_ms()).into());
                if recorder.elapsed_ms() >= voice::MAX_SECONDS * 1000 {
                    state.set_elapsed(format!("{} · massimo", mmss(recorder.elapsed_ms())).into());
                }
            }
            if let Some(p) = &self.playing {
                if p.player.finished() {
                    let id = p.id.clone();
                    self.stop_playing(window);
                    self.paused.remove(&id);
                } else {
                    busy = true;
                    let at = p.player.position_ms();
                    state.set_progress((at as f32 / p.duration_ms as f32).min(1.0));
                    state.set_position(mmss(at).into());
                }
            }
            match &self.effect {
                Some(e) if e.finished() => self.effect = None,
                Some(_) => busy = true,
                None => {}
            }
        }
        if self.waiting.is_some() {
            busy = true;
        }
        if !busy {
            self.timer.stop();
        }
    }
}

/// "1:05"
pub fn mmss(ms: u32) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Bars for a bubble: the sender's waveform, or a calm placeholder.
pub fn bars(waveform: &[u8], seed: &str) -> Vec<f32> {
    if waveform.is_empty() {
        let mut h: u32 = 2166136261;
        return (0..voice::WAVEFORM_BARS)
            .map(|i| {
                for b in seed.bytes().chain([i as u8]) {
                    h = (h ^ b as u32).wrapping_mul(16777619);
                }
                0.25 + (h % 100) as f32 / 250.0
            })
            .collect();
    }
    waveform
        .iter()
        .map(|v| (*v as f32 / 255.0).max(0.08))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_bars() {
        assert_eq!(mmss(0), "0:00");
        assert_eq!(mmss(65_400), "1:05");
        assert_eq!(bars(&[0, 255], "x"), vec![0.08, 1.0]);
        let a = bars(&[], "abc");
        assert_eq!(a.len(), voice::WAVEFORM_BARS);
        assert_eq!(a, bars(&[], "abc"));
        assert!(a.iter().all(|v| (0.2..=0.7).contains(v)));
    }
}

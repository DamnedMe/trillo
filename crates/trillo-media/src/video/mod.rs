//! Videos played inside Trillo: pictures for the window, sound for the
//! speakers, both from the same clock.
//!
//! Nothing here is a decoder of Trillo's own, which would weigh more than
//! the whole app: on Windows the computer's Media Foundation reads the file
//! (the same codecs as the Films & TV app), on Linux the `ffmpeg` program
//! that every desktop has (it reads everything a phone records). If neither
//! can open a video, [`Status::Failed`] says so and the app hands the file
//! to the computer's own player instead.
//!
//! Two threads read the file, one for the pictures and one for the sound,
//! each with a reader of its own (Media Foundation objects stay on the
//! thread that made them). A seek restarts both readers at the new time.
//! The interface asks for the picture of the moment with
//! [`VideoPlayer::tick`] a few times per frame; the sound is played as it
//! comes, a little ahead or behind trimmed against the clock, so the two
//! never drift apart.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};

#[cfg(not(windows))]
mod ffmpeg;
#[cfg(not(windows))]
use ffmpeg as backend;
#[cfg(windows)]
mod media_foundation;
#[cfg(windows)]
use media_foundation as backend;

/// One picture of the video, ready to draw.
pub struct Frame {
    /// When it is shown, from the start of the video.
    pub pts: Duration,
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA.
    pub rgba: Vec<u8>,
}

/// What a reader learns when it opens a video.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Probe {
    pub duration: Option<Duration>,
}

/// A source of pictures, from the time it was opened at.
pub(crate) trait Frames {
    /// The next picture, `None` at the end.
    fn next(&mut self) -> Result<Option<Frame>, String>;
}

/// A source of sound: stereo, interleaved, at the rate asked for.
pub(crate) trait Sound {
    /// The next samples and the time of the first, `None` at the end.
    fn next(&mut self) -> Result<Option<(Duration, Vec<f32>)>, String>;
}

/// Where the player is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Opening, or waiting for the picture after a seek.
    Loading,
    Playing,
    Paused,
    /// At the end: play starts again from the beginning.
    Ended,
    /// The computer cannot read this video.
    Failed(String),
}

/// What [`VideoPlayer::tick`] hands to the interface.
pub struct Tick {
    /// A new picture to show, if the moment has one.
    pub frame: Option<Frame>,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub status: Status,
}

enum Control {
    Seek { at: Duration, generation: u64 },
}

enum Message {
    Opened { generation: u64, probe: Probe },
    Frame { generation: u64, frame: Frame },
    End { generation: u64 },
    Failed { generation: u64, error: String },
}

/// Seconds of the video, running or still.
#[derive(Clone, Copy)]
struct Clock {
    base: f64,
    since: Option<Instant>,
}

impl Clock {
    fn position(&self) -> f64 {
        self.base + self.since.map_or(0.0, |s| s.elapsed().as_secs_f64())
    }

    fn running(&self) -> bool {
        self.since.is_some()
    }

    fn start(&mut self) {
        if self.since.is_none() {
            self.since = Some(Instant::now());
        }
    }

    fn stop(&mut self) {
        self.base = self.position();
        self.since = None;
    }
}

/// Sound read ahead of the speakers.
struct Queue {
    generation: u64,
    /// Time of the first sample waiting, in seconds.
    front: f64,
    samples: VecDeque<f32>,
    /// The reader is at the end of the file.
    ended: bool,
}

/// How much sound is read ahead, in seconds.
const AHEAD: f64 = 1.0;
/// How far the sound may be from the clock before it is trimmed or held.
const SLACK: f64 = 0.08;
/// Pictures read ahead (each a few megabytes).
const FRAMES_AHEAD: usize = 3;

struct Shared {
    clock: Mutex<Clock>,
    queue: Mutex<Queue>,
    muted: AtomicBool,
    /// Set when the player goes away: the readers stop.
    gone: AtomicBool,
    /// The current generation, for the sound reader.
    generation: AtomicU64,
}

/// One video being watched. Dropping it stops everything.
pub struct VideoPlayer {
    shared: Arc<Shared>,
    frames: Receiver<Message>,
    video_control: Sender<Control>,
    audio_control: Option<Sender<Control>>,
    _stream: Option<Stream>,
    generation: u64,
    status: Status,
    /// Play once the picture is there (after opening or a seek).
    wanted: bool,
    duration: Option<Duration>,
    /// The next picture, waiting for its time.
    next: Option<Frame>,
    /// Time of the picture on screen.
    shown: Option<Duration>,
    /// The picture reader reached the end.
    video_ended: bool,
    /// When the first picture after a seek came, to wait a little for sound.
    ready_at: Option<Instant>,
    has_sound: bool,
}

impl VideoPlayer {
    /// Starts reading `path`, playing as soon as the first picture is
    /// there. Pictures are made no larger than `max` (width, height).
    pub fn open(path: &Path, max: (u32, u32)) -> Self {
        let shared = Arc::new(Shared {
            clock: Mutex::new(Clock {
                base: 0.0,
                since: None,
            }),
            queue: Mutex::new(Queue {
                generation: 0,
                front: 0.0,
                samples: VecDeque::new(),
                ended: false,
            }),
            muted: AtomicBool::new(false),
            gone: AtomicBool::new(false),
            generation: AtomicU64::new(0),
        });
        let (tx, frames) = mpsc::sync_channel(FRAMES_AHEAD);
        let (video_control, rx) = mpsc::channel();
        {
            let path = path.to_path_buf();
            let shared = shared.clone();
            let max = (max.0.max(16), max.1.max(16));
            std::thread::Builder::new()
                .name("video".into())
                .spawn(move || read_pictures(&path, max, &tx, &rx, &shared))
                .ok();
        }
        let (audio_control, stream) = match speakers(&shared) {
            Ok((stream, rate)) => {
                let (control, rx) = mpsc::channel();
                let path = path.to_path_buf();
                let shared = shared.clone();
                std::thread::Builder::new()
                    .name("video-sound".into())
                    .spawn(move || read_sound(&path, rate, &rx, &shared))
                    .ok();
                (Some(control), Some(stream))
            }
            Err(e) => {
                tracing::warn!("video senza audio: {e}");
                (None, None)
            }
        };
        Self {
            shared,
            frames,
            video_control,
            has_sound: audio_control.is_some(),
            audio_control,
            _stream: stream,
            generation: 0,
            status: Status::Loading,
            wanted: true,
            duration: None,
            next: None,
            shown: None,
            video_ended: false,
            ready_at: None,
        }
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    pub fn position(&self) -> Duration {
        let at = self.clock().position().max(0.0);
        let at = Duration::from_secs_f64(at);
        match self.duration {
            Some(d) => at.min(d),
            None => at,
        }
    }

    fn clock(&self) -> Clock {
        self.shared.clock.lock().map(|c| *c).unwrap_or(Clock {
            base: 0.0,
            since: None,
        })
    }

    fn with_clock(&self, f: impl FnOnce(&mut Clock)) {
        if let Ok(mut c) = self.shared.clock.lock() {
            f(&mut c);
        }
    }

    /// Play or pause; at the end, play again from the start.
    pub fn toggle(&mut self) {
        match self.status {
            Status::Playing => self.pause(),
            Status::Paused => self.play(),
            Status::Ended => {
                self.wanted = true;
                self.seek(Duration::ZERO);
            }
            Status::Loading => self.wanted = !self.wanted,
            Status::Failed(_) => {}
        }
    }

    pub fn play(&mut self) {
        self.wanted = true;
        if self.status == Status::Paused {
            self.with_clock(Clock::start);
            self.status = Status::Playing;
        }
    }

    pub fn pause(&mut self) {
        self.wanted = false;
        if self.status == Status::Playing {
            self.with_clock(Clock::stop);
            self.status = Status::Paused;
        }
    }

    pub fn playing(&self) -> bool {
        match self.status {
            Status::Playing => true,
            Status::Loading => self.wanted,
            _ => false,
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    pub fn muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }

    /// Moves to `at`; the picture there shows as soon as it is read.
    pub fn seek(&mut self, at: Duration) {
        if matches!(self.status, Status::Failed(_)) {
            return;
        }
        let at = match self.duration {
            Some(d) => at.min(d.saturating_sub(Duration::from_millis(100))),
            None => at,
        };
        match self.status {
            Status::Playing => self.wanted = true,
            Status::Paused => self.wanted = false,
            _ => {}
        }
        self.generation += 1;
        let generation = self.generation;
        self.shared.generation.store(generation, Ordering::Relaxed);
        self.with_clock(|c| {
            c.stop();
            c.base = at.as_secs_f64();
        });
        if let Ok(mut q) = self.shared.queue.lock() {
            q.generation = generation;
            q.front = at.as_secs_f64();
            q.samples.clear();
            q.ended = false;
        }
        self.next = None;
        self.video_ended = false;
        self.ready_at = None;
        self.status = Status::Loading;
        let _ = self.video_control.send(Control::Seek { at, generation });
        if let Some(c) = &self.audio_control {
            let _ = c.send(Control::Seek { at, generation });
        }
        // Old pictures waiting in the channel are let go, so the reader is
        // not held up behind them.
        while let Ok(m) = self.frames.try_recv() {
            self.take(m);
        }
    }

    /// Moves by `by` seconds (negative: back).
    pub fn skip(&mut self, by: f64) {
        let at = (self.position().as_secs_f64() + by).max(0.0);
        self.seek(Duration::from_secs_f64(at));
    }

    /// Handles one message from the picture reader; returns a picture of
    /// the current generation.
    fn take(&mut self, m: Message) -> Option<Frame> {
        match m {
            Message::Opened { generation, probe } if generation == self.generation => {
                if probe.duration.is_some() {
                    self.duration = probe.duration;
                }
                None
            }
            Message::Frame { generation, frame } if generation == self.generation => Some(frame),
            Message::End { generation } if generation == self.generation => {
                self.video_ended = true;
                None
            }
            Message::Failed { generation, error } if generation == self.generation => {
                if self.shown.is_none() {
                    self.status = Status::Failed(error);
                } else {
                    // Broken further on: stop where it is.
                    tracing::warn!("video interrotto: {error}");
                    self.video_ended = true;
                }
                None
            }
            _ => None,
        }
    }

    /// The picture for this moment, and where the player is. Call it often
    /// (every 10-15 ms) while the video is open.
    pub fn tick(&mut self) -> Tick {
        let mut frame = None;
        if !matches!(self.status, Status::Failed(_)) {
            // While loading, the first picture of the new place is shown at
            // once; while playing, each picture waits for its time.
            loop {
                if self.next.is_none() {
                    match self.frames.try_recv() {
                        Ok(m) => {
                            self.next = self.take(m);
                            if self.next.is_none() {
                                continue;
                            }
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            if self.shown.is_none() && self.status == Status::Loading {
                                self.status = Status::Failed("lettore del video fermo".into());
                            }
                            self.video_ended = true;
                            break;
                        }
                    }
                }
                let Some(pts) = self.next.as_ref().map(|f| f.pts) else {
                    break;
                };
                let now = self.clock().position();
                let due = self.status == Status::Loading && self.ready_at.is_none()
                    || pts.as_secs_f64() <= now + 0.005;
                if !due {
                    break;
                }
                let f = self.next.take();
                if self.status == Status::Loading && self.ready_at.is_none() {
                    self.ready_at = Some(Instant::now());
                    self.with_clock(|c| c.base = pts.as_secs_f64());
                }
                self.shown = Some(pts);
                frame = f;
                if self.status == Status::Loading {
                    break;
                }
            }
        }
        if self.status == Status::Loading {
            if let Some(ready) = self.ready_at {
                // The picture is there; wait a moment for the sound too, so
                // the start is not silent.
                let sound_ready = !self.has_sound
                    || self
                        .shared
                        .queue
                        .lock()
                        .map(|q| q.ended || q.samples.len() > 4096)
                        .unwrap_or(true);
                if sound_ready || ready.elapsed() > Duration::from_millis(600) {
                    if self.wanted {
                        self.with_clock(Clock::start);
                        self.status = Status::Playing;
                    } else {
                        self.status = Status::Paused;
                    }
                }
            } else if self.video_ended {
                // A seek past the last picture: that is the end.
                self.status = Status::Ended;
            }
        }
        if self.status == Status::Playing && self.video_ended && self.next.is_none() {
            let end = self
                .duration
                .map(|d| d.as_secs_f64())
                .or(self.shown.map(|s| s.as_secs_f64() + 0.04))
                .unwrap_or(0.0);
            if self.clock().position() >= end - 0.02 {
                self.with_clock(|c| {
                    c.stop();
                    c.base = end;
                });
                self.status = Status::Ended;
            }
        }
        Tick {
            frame,
            position: self.position(),
            duration: self.duration,
            status: self.status.clone(),
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.shared.gone.store(true, Ordering::Relaxed);
    }
}

/// The picture reader's thread: reads from `at`, starts again on a seek.
fn read_pictures(
    path: &Path,
    max: (u32, u32),
    tx: &SyncSender<Message>,
    control: &Receiver<Control>,
    shared: &Shared,
) {
    let mut at = Duration::ZERO;
    let mut generation = 0;
    'open: loop {
        let mut frames = match backend::open_frames(path, at, max) {
            Ok((frames, probe)) => {
                if tx.send(Message::Opened { generation, probe }).is_err() {
                    return;
                }
                frames
            }
            Err(error) => {
                tracing::warn!("video non aperto: {error}");
                if tx.send(Message::Failed { generation, error }).is_err() {
                    return;
                }
                // Wait for a seek (or the end of the player).
                match control.recv() {
                    Ok(Control::Seek {
                        at: a,
                        generation: g,
                    }) => {
                        (at, generation) = (a, g);
                        continue 'open;
                    }
                    Err(_) => return,
                }
            }
        };
        loop {
            if shared.gone.load(Ordering::Relaxed) {
                return;
            }
            match latest(control) {
                Ok(Some((a, g))) => {
                    (at, generation) = (a, g);
                    continue 'open;
                }
                Ok(None) => {}
                Err(()) => return,
            }
            let message = match frames.next() {
                Ok(Some(frame)) => Message::Frame {
                    generation,
                    frame: fit(frame, max),
                },
                Ok(None) => Message::End { generation },
                Err(error) => Message::Failed { generation, error },
            };
            let last = !matches!(message, Message::Frame { .. });
            if tx.send(message).is_err() {
                return;
            }
            if last {
                // Nothing more to read until a seek.
                match control.recv() {
                    Ok(Control::Seek {
                        at: a,
                        generation: g,
                    }) => {
                        (at, generation) = (a, g);
                        continue 'open;
                    }
                    Err(_) => return,
                }
            }
        }
    }
}

/// The last seek asked for, if any; `Err` once the player is gone.
fn latest(control: &Receiver<Control>) -> Result<Option<(Duration, u64)>, ()> {
    let mut last = None;
    loop {
        match control.try_recv() {
            Ok(Control::Seek { at, generation }) => last = Some((at, generation)),
            Err(TryRecvError::Empty) => return Ok(last),
            Err(TryRecvError::Disconnected) => return Err(()),
        }
    }
}

/// The sound reader's thread: fills the queue about a second ahead.
fn read_sound(path: &Path, rate: u32, control: &Receiver<Control>, shared: &Shared) {
    let mut at = Duration::ZERO;
    let mut generation = 0;
    'open: loop {
        let mut sound = match backend::open_sound(path, at, rate) {
            Ok(Some(sound)) => Some(sound),
            Ok(None) => None,
            Err(e) => {
                tracing::warn!("audio del video non letto: {e}");
                None
            }
        };
        if sound.is_none()
            && let Ok(mut q) = shared.queue.lock()
            && q.generation == generation
        {
            q.ended = true;
        }
        loop {
            if shared.gone.load(Ordering::Relaxed) {
                return;
            }
            match latest(control) {
                Ok(Some((a, g))) => {
                    (at, generation) = (a, g);
                    continue 'open;
                }
                Ok(None) => {}
                Err(()) => return,
            }
            let Some(reader) = sound.as_mut() else {
                // No sound (or the end of it): only seeks matter now.
                std::thread::sleep(Duration::from_millis(30));
                continue;
            };
            let full = shared
                .queue
                .lock()
                .map(|q| q.samples.len() as f64 / 2.0 / f64::from(rate) > AHEAD)
                .unwrap_or(true);
            if full {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            match reader.next() {
                Ok(Some((pts, samples))) => {
                    let Ok(mut q) = shared.queue.lock() else {
                        return;
                    };
                    if q.generation != generation {
                        continue;
                    }
                    if q.samples.is_empty() {
                        q.front = pts.as_secs_f64();
                    }
                    q.samples.extend(samples);
                }
                Ok(None) | Err(_) => {
                    if let Ok(mut q) = shared.queue.lock()
                        && q.generation == generation
                    {
                        q.ended = true;
                    }
                    sound = None;
                }
            }
        }
    }
}

/// Opens the default speakers; returns the stream and its rate.
fn speakers(shared: &Arc<Shared>) -> Result<(Stream, u32), String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("nessun altoparlante")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let config = supported.config();
    let rate = config.sample_rate;
    let stream = match format {
        SampleFormat::F32 => build_output::<f32>(&device, config, shared),
        SampleFormat::I16 => build_output::<i16>(&device, config, shared),
        SampleFormat::U16 => build_output::<u16>(&device, config, shared),
        SampleFormat::I32 => build_output::<i32>(&device, config, shared),
        other => return Err(format!("formato {other} non gestito")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, rate))
}

fn build_output<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: &Arc<Shared>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let shared = shared.clone();
    let channels = usize::from(config.channels.max(1));
    let rate = f64::from(config.sample_rate);
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _| {
                let frames = data.len() / channels;
                let mut stereo = vec![0.0f32; frames * 2];
                fill(&shared, rate, &mut stereo);
                for (out, s) in data.chunks_mut(channels).zip(stereo.as_chunks::<2>().0) {
                    match out.len() {
                        1 => out[0] = T::from_sample((s[0] + s[1]) * 0.5),
                        _ => {
                            out[0] = T::from_sample(s[0]);
                            out[1] = T::from_sample(s[1]);
                            for o in &mut out[2..] {
                                *o = T::from_sample(0.0);
                            }
                        }
                    }
                }
            },
            |e| tracing::warn!("altoparlanti (video): {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// Fills `out` (stereo) with the sound due now, trimming or holding the
/// queue against the clock.
fn fill(shared: &Shared, rate: f64, out: &mut [f32]) {
    let Ok(clock) = shared.clock.lock().map(|c| *c) else {
        return;
    };
    if !clock.running() {
        return;
    }
    let now = clock.position();
    let Ok(mut q) = shared.queue.lock() else {
        return;
    };
    if q.generation != shared.generation.load(Ordering::Relaxed) {
        return;
    }
    // Late (the reader was slow): skip to now.
    if q.front < now - SLACK {
        let late = ((now - q.front) * rate) as usize;
        let drop = (late * 2).min(q.samples.len());
        q.samples.drain(..drop);
        q.front += (drop / 2) as f64 / rate;
    }
    // Early (just after a seek): hold until the clock gets there.
    if q.front > now + SLACK && !q.samples.is_empty() {
        return;
    }
    let n = out.len().min(q.samples.len() & !1);
    let gain = if shared.muted.load(Ordering::Relaxed) {
        0.0
    } else {
        1.0
    };
    for (o, s) in out.iter_mut().zip(q.samples.drain(..n)) {
        *o = s * gain;
    }
    q.front += (n / 2) as f64 / rate;
}

/// Makes a picture no larger than `max`, halving it as many times as
/// needed (an average of each square, so it stays smooth).
fn fit(frame: Frame, max: (u32, u32)) -> Frame {
    let mut factor = 1;
    while frame.width / factor > max.0 || frame.height / factor > max.1 {
        factor += 1;
    }
    if factor == 1 {
        return frame;
    }
    shrink(&frame, factor)
}

fn shrink(frame: &Frame, factor: u32) -> Frame {
    let (w, h) = (frame.width / factor, frame.height / factor);
    let f = factor as usize;
    let stride = frame.width as usize * 4;
    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
    let area = (f * f) as u32;
    for y in 0..h as usize {
        for x in 0..w as usize {
            let mut sum = [0u32; 4];
            for dy in 0..f {
                let row = (y * f + dy) * stride + x * f * 4;
                for px in frame.rgba[row..row + f * 4].as_chunks::<4>().0 {
                    for c in 0..4 {
                        sum[c] += u32::from(px[c]);
                    }
                }
            }
            rgba.extend(sum.map(|s| (s / area) as u8));
        }
    }
    Frame {
        pts: frame.pts,
        width: w,
        height: h,
        rgba,
    }
}

/// Turns a picture by 90, 180 or 270 degrees clockwise (phones record
/// standing videos lying down, with a note to turn them).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn rotate(frame: Frame, degrees: u32) -> Frame {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let px = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        [
            frame.rgba[i],
            frame.rgba[i + 1],
            frame.rgba[i + 2],
            frame.rgba[i + 3],
        ]
    };
    let mut rgba = Vec::with_capacity(frame.rgba.len());
    let (nw, nh) = match degrees % 360 {
        90 => {
            for y in 0..w {
                for x in 0..h {
                    rgba.extend(px(y, h - 1 - x));
                }
            }
            (h, w)
        }
        180 => {
            for y in 0..h {
                for x in 0..w {
                    rgba.extend(px(w - 1 - x, h - 1 - y));
                }
            }
            (w, h)
        }
        270 => {
            for y in 0..w {
                for x in 0..h {
                    rgba.extend(px(w - 1 - y, x));
                }
            }
            (h, w)
        }
        _ => return frame,
    };
    Frame {
        pts: frame.pts,
        width: nw as u32,
        height: nh as u32,
        rgba,
    }
}

/// Any channel layout to stereo: the first two channels, the centre (if
/// any) mixed into both; one channel goes to both sides.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn to_stereo(samples: &[f32], channels: usize) -> Vec<f32> {
    match channels {
        0 => Vec::new(),
        1 => samples.iter().flat_map(|&s| [s, s]).collect(),
        2 => samples.to_vec(),
        n => samples
            .chunks_exact(n)
            .flat_map(|f| {
                let c = f[2] * 0.7;
                [f[0] + c, f[1] + c]
            })
            .collect(),
    }
}

/// Stereo from one rate to another, by linear interpolation; it keeps its
/// place between calls so the joins are seamless.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct Resampler {
    step: f64,
    pos: f64,
    last: [f32; 2],
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        Self {
            step: f64::from(from) / f64::from(to.max(1)),
            pos: 0.0,
            last: [0.0; 2],
        }
    }

    pub fn run(&mut self, input: &[f32]) -> Vec<f32> {
        if (self.step - 1.0).abs() < 1e-9 {
            return input.to_vec();
        }
        let frames = input.len() / 2;
        let mut out = Vec::with_capacity((frames as f64 / self.step) as usize * 2 + 4);
        // Position -1 is the last sample of the previous call.
        let at = |i: isize, c: usize| {
            if i < 0 {
                self.last[c]
            } else {
                input[i as usize * 2 + c]
            }
        };
        while self.pos < frames as f64 - 1.0 {
            let i = self.pos.floor() as isize;
            let t = (self.pos - i as f64) as f32;
            for c in 0..2 {
                out.push(at(i, c) * (1.0 - t) + at(i + 1, c) * t);
            }
            self.pos += self.step;
        }
        if frames > 0 {
            self.last = [input[(frames - 1) * 2], input[(frames - 1) * 2 + 1]];
            self.pos -= frames as f64;
        }
        out
    }
}

#[cfg(test)]
mod tests;

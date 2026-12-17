//! A video played inside Trillo, in the same large view as a photo.
//!
//! A click on a video opens the view at once ("Carico il video…"), the
//! engine downloads it, and the player (`trillo_media::video`) shows it
//! with its sound. The view covers the window, so further clicks on the
//! same video cannot open it again; a click on the same video while it is
//! open does nothing. Only a video the computer cannot read inside Trillo
//! (on Linux: no ffmpeg; on Windows: a format without its codec) goes to
//! the computer's own player, once.

use std::path::PathBuf;
use std::time::Duration;

use slint::Image;
#[cfg(feature = "sound")]
use slint::{ComponentHandle, Rgba8Pixel, SharedPixelBuffer};
use trillo_core::content::FileRef;

#[cfg(feature = "sound")]
use trillo_media::video::{Status, VideoPlayer};

/// Clicks this soon after the view opened are the rest of the double or
/// triple click that opened it: they neither pause nor close it.
pub const SETTLE: Duration = Duration::from_millis(600);
/// How often the picture is brought up to date.
const TICK: Duration = Duration::from_millis(12);
/// The largest picture made, in pixels (a larger one only costs time).
const LARGEST: (u32, u32) = (1920, 1080);

pub struct Watch {
    window: slint::Weak<crate::MainWindow>,
    /// The video in the view, if one is.
    blob: Option<String>,
    path: Option<PathBuf>,
    #[cfg(feature = "sound")]
    player: Option<VideoPlayer>,
    timer: slint::Timer,
    on_tick: fn(),
    opened: std::time::Instant,
}

impl Watch {
    /// `on_tick` is called every few milliseconds while a video is open;
    /// it calls [`Watch::tick`].
    pub fn new(window: slint::Weak<crate::MainWindow>, on_tick: fn()) -> Self {
        Self {
            window,
            blob: None,
            path: None,
            #[cfg(feature = "sound")]
            player: None,
            timer: slint::Timer::default(),
            on_tick,
            opened: std::time::Instant::now(),
        }
    }

    /// Whether this video is the one in the view.
    pub fn showing(&self, blob: &str) -> bool {
        self.blob.as_deref() == Some(blob)
    }

    /// Opens the view for a video; `true` when the engine must be asked
    /// for it (not when it is already open).
    pub fn open(&mut self, file: &FileRef, title: &str) -> bool {
        let Some(w) = self.window.upgrade() else {
            return false;
        };
        if self.showing(&file.blob) && w.get_viewer_open() {
            return false;
        }
        self.stop();
        self.opened = std::time::Instant::now();
        self.blob = Some(file.blob.clone());
        w.set_viewer_blob(file.blob.clone().into());
        w.set_viewer_title(title.into());
        w.set_viewer_picture(Image::default());
        w.set_viewer_note("Carico il video…".into());
        w.set_viewer_video(true);
        w.set_viewer_playing(true);
        w.set_viewer_progress(0.0);
        w.set_viewer_at("0:00".into());
        w.set_viewer_length("".into());
        w.set_viewer_seconds(0.0);
        w.set_viewer_open(true);
        true
    }

    /// The engine has the video (or could not have it). Returns a message
    /// for the person when the view had to close.
    pub fn ready(&mut self, blob: &str, path: Result<PathBuf, String>) -> Option<String> {
        if !self.showing(blob) {
            return None;
        }
        let path = match path {
            Ok(path) => path,
            Err(e) => {
                self.close_view();
                return Some(e);
            }
        };
        self.path = Some(path.clone());
        #[cfg(feature = "sound")]
        {
            let w = self.window.upgrade()?;
            let size = w.window().size();
            let max = (
                size.width.clamp(320, LARGEST.0),
                size.height.clamp(240, LARGEST.1),
            );
            self.player = Some(VideoPlayer::open(&path, max));
            self.timer
                .start(slint::TimerMode::Repeated, TICK, self.on_tick);
            None
        }
        #[cfg(not(feature = "sound"))]
        {
            let _ = (TICK, LARGEST);
            Some(self.outside(false))
        }
    }

    /// Hands the video to the computer's player and closes the view.
    /// `ffmpeg_missing`: on Linux, the reason is that ffmpeg is not there.
    fn outside(&mut self, ffmpeg_missing: bool) -> String {
        let path = self.path.clone();
        self.close_view();
        match path.map(|p| crate::media::play_outside(&p)) {
            Some(Ok(())) if ffmpeg_missing => {
                "Per vedere i video dentro Trillo installa ffmpeg: intanto l'ho aperto con il lettore del computer".into()
            }
            Some(Ok(())) => {
                "Trillo non sa leggere questo video: l'ho aperto con il lettore del computer".into()
            }
            Some(Err(e)) => {
                tracing::warn!("video non aperto fuori: {e}");
                "Questo video non si apre: salvalo con il clic destro".into()
            }
            None => "Questo video non si apre: salvalo con il clic destro".into(),
        }
    }

    /// Brings the picture and the controls up to date. Returns a message
    /// for the person when the video went to the computer's player.
    pub fn tick(&mut self) -> Option<String> {
        #[cfg(feature = "sound")]
        {
            let w = self.window.upgrade()?;
            let player = self.player.as_mut()?;
            let tick = player.tick();
            if let Status::Failed(e) = &tick.status {
                tracing::warn!("video non letto in Trillo: {e}");
                let missing = e == "manca ffmpeg";
                return Some(self.outside(missing));
            }
            if let Some(f) = tick.frame {
                let pixels =
                    SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&f.rgba, f.width, f.height);
                w.set_viewer_picture(Image::from_rgba8(pixels));
                w.set_viewer_note("".into());
            }
            w.set_viewer_playing(player.playing());
            w.set_viewer_muted(player.muted());
            let at = tick.position.as_secs_f32();
            w.set_viewer_at(clock(at).into());
            match tick.duration {
                Some(d) if !d.is_zero() => {
                    let d = d.as_secs_f32();
                    w.set_viewer_progress((at / d).clamp(0.0, 1.0));
                    w.set_viewer_length(clock(d).into());
                    w.set_viewer_seconds(d);
                }
                _ => w.set_viewer_progress(0.0),
            }
        }
        None
    }

    pub fn toggle(&mut self) {
        if self.opened.elapsed() < SETTLE {
            return;
        }
        #[cfg(feature = "sound")]
        if let Some(p) = self.player.as_mut() {
            p.toggle();
        }
        self.tick();
    }

    /// Moves to a point of the bar, 0 to 1.
    pub fn seek(&mut self, fraction: f32) {
        #[cfg(feature = "sound")]
        if let Some(p) = self.player.as_mut()
            && let Some(d) = p.duration()
        {
            p.seek(d.mul_f32(fraction.clamp(0.0, 1.0)));
        }
        let _ = fraction;
        self.tick();
    }

    pub fn skip(&mut self, seconds: f32) {
        #[cfg(feature = "sound")]
        if let Some(p) = self.player.as_mut() {
            p.skip(f64::from(seconds));
        }
        let _ = seconds;
        self.tick();
    }

    pub fn mute(&mut self) {
        #[cfg(feature = "sound")]
        if let Some(p) = self.player.as_mut() {
            p.set_muted(!p.muted());
        }
        self.tick();
    }

    /// Stops the player (the view stays as it is).
    fn stop(&mut self) {
        self.timer.stop();
        #[cfg(feature = "sound")]
        {
            self.player = None;
        }
        self.blob = None;
        self.path = None;
    }

    /// The view closed (Esc, Chiudi, a click outside).
    pub fn closed(&mut self) {
        self.stop();
        if let Some(w) = self.window.upgrade() {
            w.set_viewer_video(false);
        }
    }

    fn close_view(&mut self) {
        self.closed();
        if let Some(w) = self.window.upgrade() {
            w.set_viewer_open(false);
            w.set_viewer_blob("".into());
            w.set_viewer_picture(Image::default());
            w.set_viewer_note("".into());
        }
    }
}

/// "1:05", "12:00", "1:02:03".
fn clock(seconds: f32) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times_read_like_a_player() {
        assert_eq!(super::clock(0.4), "0:00");
        assert_eq!(super::clock(65.9), "1:05");
        assert_eq!(super::clock(3723.0), "1:02:03");
    }
}

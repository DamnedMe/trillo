//! Calls for Trillo.
//!
//! The user interface never talks to LiveKit or to the camera directly: it
//! starts a call, receives [`CallEvent`]s through a callback and sends
//! [`CallCommand`]s through a [`CallHandle`]. The same events come from a
//! real call ([`livekit_call`], feature `livekit`) or from the offline demo
//! ([`demo`]), so the interface can be built and tested without a server.

use std::sync::Arc;

pub mod demo;
pub mod synth;
pub mod tones;
pub mod voice;

#[cfg(feature = "sound")]
pub mod video;

#[cfg(feature = "camera")]
pub mod camera;

#[cfg(feature = "livekit")]
pub mod livekit_call;

/// Id of the local participant in events.
pub const LOCAL_ID: &str = "local";

/// Which video of a participant a frame belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoKind {
    Camera,
    Screen,
}

/// One decoded video frame, ready for the interface (RGBA, 8 bits per channel).
#[derive(Clone)]
pub struct VideoFrame {
    pub participant: String,
    pub kind: VideoKind,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoFrame")
            .field("participant", &self.participant)
            .field("kind", &self.kind)
            .field("size", &(self.width, self.height))
            .finish()
    }
}

/// Something that happened in the call.
#[derive(Debug, Clone)]
pub enum CallEvent {
    /// Joined the room.
    Connected,
    ParticipantJoined {
        id: String,
        name: String,
    },
    ParticipantLeft {
        id: String,
    },
    Video(VideoFrame),
    /// A participant stopped sending this video.
    VideoEnded {
        participant: String,
        kind: VideoKind,
    },
    MicMuted {
        participant: String,
        muted: bool,
    },
    /// Who is talking right now (may be empty).
    Speaking {
        participants: Vec<String>,
    },
    /// What can be shared, answering [`CallCommand::ListScreens`]. It comes
    /// twice: at once without pictures, then the same list with them.
    ScreenOptions(Vec<ScreenOption>),
    /// Your own screen share is running. `label` says what is shared, e.g.
    /// "Schermo 1" or a window title (empty when the system chose it).
    ///
    /// Your own share sends no preview frames: showing the shared screen
    /// inside the call window would capture itself again and again.
    ScreenShareStarted {
        window: bool,
        label: String,
    },
    /// Something went wrong but the call goes on.
    Warning(String),
    /// What this device received from the call server since the last
    /// report, and for how many seconds it was in the call. Comes about
    /// every half minute, and once more on leaving. The app adds it to the
    /// team's monthly total, which the call server's free plan caps.
    Traffic {
        bytes: u64,
        seconds: u64,
    },
    /// The call ended, by choice or because the connection dropped.
    Disconnected {
        reason: String,
    },
}

/// Something the person asks the call to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallCommand {
    SetMicrophone(bool),
    SetCamera(bool),
    /// Lists screens and windows; the answer is [`CallEvent::ScreenOptions`].
    ListScreens,
    /// Starts sharing. `None` lets the system ask (the portal on Linux) or
    /// takes the first screen.
    ShareScreen(Option<ScreenSource>),
    StopScreenShare,
    Leave,
}

/// A screen or a window that can be shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenSource {
    pub window: bool,
    pub id: u64,
}

/// One entry of the "what do you want to share" list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenOption {
    pub source: ScreenSource,
    /// "Schermo 1", or the window title.
    pub label: String,
    /// A small picture of the window, when it could be taken.
    pub thumbnail: Option<Thumbnail>,
}

/// A small RGBA picture (8 bits per channel), at most [`Thumbnail::MAX_W`] wide.
#[derive(Clone, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Thumbnail {
    pub const MAX_W: u32 = 320;
    pub const MAX_H: u32 = 200;

    /// Shrinks a BGRA desktop frame (rows `stride` bytes apart) to fit
    /// MAX_W x MAX_H, by nearest pixel: enough for a picker card.
    pub fn from_bgra(data: &[u8], width: u32, height: u32, stride: usize) -> Option<Self> {
        if width == 0
            || height == 0
            || data.len() < stride * (height as usize - 1) + width as usize * 4
        {
            return None;
        }
        let scale = (Self::MAX_W as f32 / width as f32)
            .min(Self::MAX_H as f32 / height as f32)
            .min(1.0);
        let w = ((width as f32 * scale) as u32).max(1);
        let h = ((height as f32 * scale) as u32).max(1);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let sy = (y as u64 * height as u64 / h as u64) as usize;
            for x in 0..w {
                let sx = (x as u64 * width as u64 / w as u64) as usize;
                let i = sy * stride + sx * 4;
                rgba.extend_from_slice(&[data[i + 2], data[i + 1], data[i], 255]);
            }
        }
        Some(Self {
            width: w,
            height: h,
            rgba,
        })
    }
}

impl std::fmt::Debug for Thumbnail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thumbnail({}x{})", self.width, self.height)
    }
}

/// Whether the window title belongs to Trillo itself, which is never
/// offered: sharing the call window is the same endless mirror.
pub fn is_own_window(title: &str) -> bool {
    title == "Trillo" || title.starts_with("Trillo · ")
}

/// Receives call events. Called from a media thread, never from the UI thread.
pub type EventSink = Arc<dyn Fn(CallEvent) + Send + Sync>;

/// Lets the interface control a running call.
#[derive(Clone)]
pub struct CallHandle {
    send: Arc<dyn Fn(CallCommand) + Send + Sync>,
}

impl CallHandle {
    pub fn new(send: impl Fn(CallCommand) + Send + Sync + 'static) -> Self {
        Self {
            send: Arc::new(send),
        }
    }

    pub fn send(&self, command: CallCommand) {
        (self.send)(command);
    }
}

impl std::fmt::Debug for CallHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CallHandle")
    }
}

/// Errors that stop a call from starting.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("connessione alla chiamata non riuscita: {0}")]
    Connect(String),
    #[error("questa versione di Trillo è stata compilata senza chiamate reali")]
    LiveKitDisabled,
}

/// Starts the local camera: the webcam when there is one.
///
/// Without a webcam it returns a short sentence for the person (why there
/// is no video) and the tile shows the initials. Set
/// `TRILLO_FAKE_CAMERA=1` to send a generated picture instead (handy to test
/// calls on machines without a camera).
///
/// `on_frame` receives RGBA frames on a capture thread. Dropping the returned
/// value stops the capture.
pub fn start_local_video(
    on_frame: impl Fn(u32, u32, Vec<u8>) + Send + 'static,
) -> Result<LocalVideo, String> {
    let on_frame: FrameFn = Box::new(on_frame);
    let fake = std::env::var("TRILLO_FAKE_CAMERA").is_ok_and(|v| v == "1");
    if fake {
        return Ok(LocalVideo::Synthetic(synth::Generator::start(
            synth::Pattern::Person { hue: 28.0, seed: 7 },
            on_frame,
        )));
    }
    #[cfg(feature = "camera")]
    {
        match camera::Webcam::start(on_frame) {
            Ok(cam) => Ok(LocalVideo::Webcam(cam)),
            Err((err, _)) => {
                tracing::warn!("webcam non disponibile: {err}");
                Err(err)
            }
        }
    }
    #[cfg(not(feature = "camera"))]
    {
        drop(on_frame);
        Err("Questa versione di Trillo non usa la webcam".into())
    }
}

/// Callback that receives RGBA frames: width, height, pixels.
pub type FrameFn = Box<dyn Fn(u32, u32, Vec<u8>) + Send + 'static>;

/// Keeps a local video source running; drop it to stop.
pub enum LocalVideo {
    #[cfg(feature = "camera")]
    Webcam(camera::Webcam),
    Synthetic(synth::Generator),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_shrinks_and_swaps_channels() {
        // 640x400 blue-ish BGRA frame with 8 bytes of row padding.
        let (w, h, stride) = (640u32, 400u32, 640 * 4 + 8);
        let mut data = vec![0u8; stride * h as usize];
        for row in data.chunks_exact_mut(stride) {
            for px in row[..w as usize * 4].as_chunks_mut::<4>().0 {
                *px = [200, 100, 10, 255];
            }
        }
        let t = Thumbnail::from_bgra(&data, w, h, stride).unwrap();
        assert_eq!((t.width, t.height), (320, 200));
        assert_eq!(&t.rgba[..4], &[10, 100, 200, 255]);
        assert!(Thumbnail::from_bgra(&data[..10], w, h, stride).is_none());
    }

    #[test]
    fn own_windows_are_recognised() {
        assert!(is_own_window("Trillo"));
        assert!(is_own_window("Trillo · Videochiamata"));
        assert!(!is_own_window("Trillo note.txt - Blocco note"));
    }
}

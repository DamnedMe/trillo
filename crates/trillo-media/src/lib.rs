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
pub mod voice;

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
    /// What can be shared, answering [`CallCommand::ListScreens`].
    ScreenOptions(Vec<ScreenOption>),
    /// Your own screen share is running. `label` says what is shared, e.g.
    /// "Schermo 1" or a window title (empty when the system chose it).
    ///
    /// Your own share sends no preview frames: showing the shared screen
    /// inside the call window would capture itself again and again.
    ScreenShareStarted { window: bool, label: String },
    /// Something went wrong but the call goes on.
    Warning(String),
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
/// Without a webcam it returns `None` and the tile shows the initials. Set
/// `TRILLO_FAKE_CAMERA=1` to send a generated picture instead (handy to test
/// calls on machines without a camera).
///
/// `on_frame` receives RGBA frames on a capture thread. Dropping the returned
/// value stops the capture.
pub fn start_local_video(
    on_frame: impl Fn(u32, u32, Vec<u8>) + Send + 'static,
) -> Option<LocalVideo> {
    let on_frame: FrameFn = Box::new(on_frame);
    let fake = std::env::var("TRILLO_FAKE_CAMERA").is_ok_and(|v| v == "1");
    if fake {
        return Some(LocalVideo::Synthetic(synth::Generator::start(
            synth::Pattern::Person { hue: 28.0, seed: 7 },
            on_frame,
        )));
    }
    #[cfg(feature = "camera")]
    {
        match camera::Webcam::start(on_frame) {
            Ok(cam) => Some(LocalVideo::Webcam(cam)),
            Err((err, _)) => {
                tracing::warn!("webcam non disponibile: {err}");
                None
            }
        }
    }
    #[cfg(not(feature = "camera"))]
    {
        drop(on_frame);
        None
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

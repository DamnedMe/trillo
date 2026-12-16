//! Real calls through a LiveKit server (SFU).
//!
//! One thread runs a small Tokio runtime that owns the [`Room`]. The
//! interface talks to it only through [`CallCommand`]s and [`CallEvent`]s.
//!
//! - Microphone and speakers go through LiveKit's platform audio, which
//!   brings echo cancellation, noise suppression and gain control.
//! - The camera comes from [`crate::start_local_video`] and is pushed into a
//!   `NativeVideoSource` as I420 frames.
//! - Screen share uses libwebrtc's desktop capturer (on Wayland it goes
//!   through the PipeWire portal, so the system asks what to share).
//! - With an `e2ee_key`, every audio and video frame is encrypted with
//!   AES-GCM before it leaves the PC: the server forwards what it cannot read.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::prelude::*;
use livekit::webrtc::desktop_capturer::{
    DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
};
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::video_frame::{
    I420Buffer, VideoFormatType, VideoFrame as RtcVideoFrame, VideoRotation,
};
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};
use livekit::webrtc::video_stream::native::NativeVideoStream;
use tokio::sync::mpsc;

use crate::{
    CallCommand, CallEvent, CallHandle, EventSink, LOCAL_ID, LocalVideo, ScreenOption,
    ScreenSource, Thumbnail, VideoFrame, VideoKind,
};

/// Where and how to join.
#[derive(Debug, Clone)]
pub struct ConnectOptions {
    /// LiveKit URL, e.g. `ws://192.168.1.10:7880` or `wss://call.example.it`.
    pub url: String,
    /// Token from `trillo-server` (or `lk token create` while testing).
    pub token: String,
    /// Frame encryption key shared by everybody in the call (32 bytes).
    pub e2ee_key: Option<Vec<u8>>,
    /// Whether the webcam starts on. When off it is not opened at all until
    /// [`CallCommand::SetCamera`]`(true)`.
    pub camera: bool,
}

/// Remote videos are converted at most this often, to spare the CPU.
const MAX_REMOTE_FPS: u64 = 30;

/// Joins the call on a background thread and returns at once.
///
/// Progress and failures arrive as events: `Connected` first, or
/// `Disconnected` with the reason if joining failed.
pub fn connect(options: ConnectOptions, sink: EventSink) -> CallHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let thread_sink = sink.clone();
    let spawned = std::thread::Builder::new()
        .name("trillo-call".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    thread_sink(CallEvent::Disconnected {
                        reason: format!("avvio non riuscito: {e}"),
                    });
                    return;
                }
            };
            runtime.block_on(run(options, thread_sink, rx));
        });
    if let Err(e) = spawned {
        sink(CallEvent::Disconnected {
            reason: format!("avvio non riuscito: {e}"),
        });
    }
    CallHandle::new(move |command| {
        let _ = tx.send(command);
    })
}

struct CameraPublication {
    sid: TrackSid,
    _capture: LocalVideo,
}

struct ScreenPublication {
    sid: TrackSid,
    _capture: ScreenCapture,
}

async fn run(
    options: ConnectOptions,
    sink: EventSink,
    mut commands: mpsc::UnboundedReceiver<CallCommand>,
) {
    // Platform audio must exist before joining so that remote audio plays.
    let audio = match PlatformAudio::new() {
        Ok(audio) => {
            let _ = audio.configure_audio_processing(AudioProcessingOptions {
                echo_cancellation: true,
                noise_suppression: true,
                auto_gain_control: true,
                prefer_hardware_processing: true,
            });
            Some(audio)
        }
        Err(e) => {
            sink(CallEvent::Warning(format!("audio non disponibile: {e}")));
            None
        }
    };

    let mut room_options = RoomOptions::default();
    // No adaptive stream here: with it the server sends every remote video
    // at its lowest layer (320x180) until the client reports how big each
    // video is drawn, and this SDK has no way to report it. Without it the
    // server starts at the best layer and steps down only when the network
    // cannot carry it.
    room_options.adaptive_stream = false;
    room_options.dynacast = true;
    if let Some(key) = options.e2ee_key.clone() {
        room_options.encryption = Some(E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider: KeyProvider::with_shared_key(KeyProviderOptions::default(), key),
        });
    }

    let (room, mut events) = match Room::connect(&options.url, &options.token, room_options).await {
        Ok(joined) => joined,
        Err(e) => {
            sink(CallEvent::Disconnected {
                reason: format!("connessione non riuscita: {e}"),
            });
            return;
        }
    };
    let local_identity = room.local_participant().identity().to_string();
    sink(CallEvent::Connected);
    for participant in room.remote_participants().values() {
        sink(CallEvent::ParticipantJoined {
            id: participant.identity().to_string(),
            name: display_name(&participant.name(), participant.identity().as_str()),
        });
    }

    // Microphone.
    let mic = match &audio {
        Some(audio) => {
            let track = LocalAudioTrack::create_audio_track("microfono", audio.rtc_source());
            let publish = room
                .local_participant()
                .publish_track(
                    LocalTrack::Audio(track.clone()),
                    TrackPublishOptions {
                        source: TrackSource::Microphone,
                        ..Default::default()
                    },
                )
                .await;
            match publish {
                Ok(_) => Some(track),
                Err(e) => {
                    sink(CallEvent::Warning(format!("microfono non pubblicato: {e}")));
                    None
                }
            }
        }
        None => None,
    };

    let mut camera = if options.camera {
        publish_camera(&room, &sink).await
    } else {
        None
    };
    let mut screen: Option<ScreenPublication> = None;
    let mut remote_videos: HashMap<TrackSid, tokio::task::JoinHandle<()>> = HashMap::new();
    let mut traffic = Traffic::new();
    let mut traffic_tick = tokio::time::interval(TRAFFIC_EVERY);
    traffic_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = traffic_tick.tick() => traffic.report(&room, &sink).await,
            event = events.recv() => {
                let Some(event) = event else { break };
                if handle_room_event(event, &local_identity, &sink, &mut remote_videos) {
                    break;
                }
            }
            command = commands.recv() => {
                match command {
                    None | Some(CallCommand::Leave) => {
                        traffic.report(&room, &sink).await;
                        let _ = room.close().await;
                        sink(CallEvent::Disconnected { reason: "Hai lasciato la chiamata".into() });
                        break;
                    }
                    Some(CallCommand::SetMicrophone(on)) => {
                        if let Some(track) = &mic {
                            if on { track.unmute() } else { track.mute() }
                        }
                        sink(CallEvent::MicMuted { participant: LOCAL_ID.into(), muted: !on });
                    }
                    Some(CallCommand::SetCamera(true)) => {
                        if camera.is_none() {
                            camera = publish_camera(&room, &sink).await;
                        }
                    }
                    Some(CallCommand::SetCamera(false)) => {
                        if let Some(CameraPublication { sid, _capture: capture }) = camera.take() {
                            // Stop the webcam first, so no frame arrives
                            // after VideoEnded and freezes on the tile.
                            drop(capture);
                            let _ = room.local_participant().unpublish_track(&sid).await;
                            sink(CallEvent::VideoEnded { participant: LOCAL_ID.into(), kind: VideoKind::Camera });
                        }
                    }
                    Some(CallCommand::ListScreens) => {
                        let sink = sink.clone();
                        std::thread::spawn(move || {
                            let options = list_screen_options();
                            sink(CallEvent::ScreenOptions(options.clone()));
                            sink(CallEvent::ScreenOptions(with_window_pictures(options)));
                        });
                    }
                    Some(CallCommand::ShareScreen(chosen)) => {
                        if screen.is_none() {
                            screen = publish_screen(&room, &sink, chosen).await;
                        }
                    }
                    Some(CallCommand::StopScreenShare) => {
                        if let Some(scr) = screen.take() {
                            let _ = room.local_participant().unpublish_track(&scr.sid).await;
                            sink(CallEvent::VideoEnded { participant: LOCAL_ID.into(), kind: VideoKind::Screen });
                        }
                    }
                }
            }
        }
    }

    for (_, task) in remote_videos.drain() {
        task.abort();
    }
    drop(camera);
    drop(screen);
    drop(audio);
}

/// How often what was received is reported (see [`CallEvent::Traffic`]).
const TRAFFIC_EVERY: Duration = Duration::from_secs(30);

/// Counts what the call server sent to this device: the bytes received by
/// both of its connections, which is what LiveKit Cloud bills as data
/// transfer. The counters of a connection start again from zero when the
/// SDK replaces it (a full reconnection); a smaller number is then taken as
/// all new.
struct Traffic {
    last_publisher: u64,
    last_subscriber: u64,
    since: Instant,
}

impl Traffic {
    fn new() -> Self {
        Self {
            last_publisher: 0,
            last_subscriber: 0,
            since: Instant::now(),
        }
    }

    async fn report(&mut self, room: &Room, sink: &EventSink) {
        let Ok(stats) = room.get_stats().await else {
            return;
        };
        let publisher = received(&stats.publisher_stats);
        let subscriber = received(&stats.subscriber_stats);
        let grown = |now: u64, last: u64| if now >= last { now - last } else { now };
        let bytes = grown(publisher, self.last_publisher) + grown(subscriber, self.last_subscriber);
        self.last_publisher = publisher;
        self.last_subscriber = subscriber;
        let seconds = self.since.elapsed().as_secs();
        // Whole seconds only: the rest counts in the next report.
        self.since += Duration::from_secs(seconds);
        if bytes > 0 || seconds > 0 {
            sink(CallEvent::Traffic { bytes, seconds });
        }
    }
}

fn received(stats: &[livekit::webrtc::stats::RtcStats]) -> u64 {
    stats
        .iter()
        .map(|s| match s {
            livekit::webrtc::stats::RtcStats::Transport(t) => t.transport.bytes_received,
            _ => 0,
        })
        .sum()
}

/// Returns `true` when the call is over.
fn handle_room_event(
    event: RoomEvent,
    local_identity: &str,
    sink: &EventSink,
    remote_videos: &mut HashMap<TrackSid, tokio::task::JoinHandle<()>>,
) -> bool {
    let id_of = |identity: &str| {
        if identity == local_identity {
            LOCAL_ID.to_string()
        } else {
            identity.to_string()
        }
    };
    match event {
        RoomEvent::ParticipantConnected(p) => sink(CallEvent::ParticipantJoined {
            id: p.identity().to_string(),
            name: display_name(&p.name(), p.identity().as_str()),
        }),
        RoomEvent::ParticipantDisconnected(p) => sink(CallEvent::ParticipantLeft {
            id: p.identity().to_string(),
        }),
        RoomEvent::TrackSubscribed {
            track: RemoteTrack::Video(track),
            publication,
            participant,
        } => {
            let kind = if publication.source() == TrackSource::Screenshare {
                VideoKind::Screen
            } else {
                VideoKind::Camera
            };
            let id = participant.identity().to_string();
            let sid = publication.sid();
            let task = tokio::spawn(forward_remote_video(track, id, kind, sink.clone()));
            if let Some(old) = remote_videos.insert(sid, task) {
                old.abort();
            }
        }
        RoomEvent::TrackUnsubscribed {
            publication,
            participant,
            ..
        } => {
            if let Some(task) = remote_videos.remove(&publication.sid()) {
                task.abort();
                let kind = if publication.source() == TrackSource::Screenshare {
                    VideoKind::Screen
                } else {
                    VideoKind::Camera
                };
                sink(CallEvent::VideoEnded {
                    participant: participant.identity().to_string(),
                    kind,
                });
            }
        }
        RoomEvent::TrackMuted {
            participant,
            publication,
        } if publication.kind() == TrackKind::Audio => {
            sink(CallEvent::MicMuted {
                participant: id_of(participant.identity().as_str()),
                muted: true,
            });
        }
        RoomEvent::TrackUnmuted {
            participant,
            publication,
        } if publication.kind() == TrackKind::Audio => {
            sink(CallEvent::MicMuted {
                participant: id_of(participant.identity().as_str()),
                muted: false,
            });
        }
        RoomEvent::ActiveSpeakersChanged { speakers } => sink(CallEvent::Speaking {
            participants: speakers
                .iter()
                .map(|p| id_of(p.identity().as_str()))
                .collect(),
        }),
        RoomEvent::Disconnected { reason } => {
            sink(CallEvent::Disconnected {
                reason: format!("chiamata chiusa ({reason:?})"),
            });
            return true;
        }
        _ => {}
    }
    false
}

fn display_name(name: &str, identity: &str) -> String {
    if name.trim().is_empty() {
        identity.to_string()
    } else {
        name.to_string()
    }
}

/// Decodes a remote video into RGBA frames for the interface.
async fn forward_remote_video(
    track: RemoteVideoTrack,
    participant: String,
    kind: VideoKind,
    sink: EventSink,
) {
    let mut stream = NativeVideoStream::new(track.rtc_track());
    let min_gap = Duration::from_millis(1000 / MAX_REMOTE_FPS);
    let mut last = Instant::now() - min_gap;
    while let Some(frame) = stream.next().await {
        if last.elapsed() < min_gap {
            continue;
        }
        last = Instant::now();
        let (w, h) = (frame.buffer.width(), frame.buffer.height());
        if w == 0 || h == 0 {
            continue;
        }
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        // libyuv's "ABGR" is R, G, B, A in memory: what the interface wants.
        frame
            .buffer
            .to_argb(VideoFormatType::ABGR, &mut rgba, w * 4, w as i32, h as i32);
        sink(CallEvent::Video(VideoFrame {
            participant: participant.clone(),
            kind,
            width: w,
            height: h,
            rgba,
        }));
    }
}

/// Converts an RGBA picture to I420 and hands it to WebRTC.
fn push_rgba(source: &NativeVideoSource, w: u32, h: u32, rgba: &[u8]) {
    let mut buffer = I420Buffer::new(w, h);
    let (sy, su, sv) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    yuv_helper::abgr_to_i420(rgba, w * 4, y, sy, u, su, v, sv, w as i32, h as i32);
    source.capture_frame(&RtcVideoFrame::new(VideoRotation::VideoRotation0, buffer));
}

async fn publish_camera(room: &Room, sink: &EventSink) -> Option<CameraPublication> {
    let source = NativeVideoSource::new(
        VideoResolution {
            width: 1280,
            height: 720,
        },
        false,
    );
    let track =
        LocalVideoTrack::create_video_track("camera", RtcVideoSource::Native(source.clone()));
    let preview = sink.clone();
    let capture = match crate::start_local_video(move |w, h, rgba| {
        push_rgba(&source, w, h, &rgba);
        preview(CallEvent::Video(VideoFrame {
            participant: LOCAL_ID.into(),
            kind: VideoKind::Camera,
            width: w,
            height: h,
            rgba,
        }));
    }) {
        Ok(capture) => capture,
        Err(why) => {
            sink(CallEvent::Warning(why));
            return None;
        }
    };
    let options = TrackPublishOptions {
        source: TrackSource::Camera,
        ..Default::default()
    };
    match room
        .local_participant()
        .publish_track(LocalTrack::Video(track), options)
        .await
    {
        Ok(publication) => Some(CameraPublication {
            sid: publication.sid(),
            _capture: capture,
        }),
        Err(e) => {
            sink(CallEvent::Warning(format!(
                "videocamera non pubblicata: {e}"
            )));
            None
        }
    }
}

async fn publish_screen(
    room: &Room,
    sink: &EventSink,
    chosen: Option<ScreenSource>,
) -> Option<ScreenPublication> {
    let ended = || {
        sink(CallEvent::VideoEnded {
            participant: LOCAL_ID.into(),
            kind: VideoKind::Screen,
        })
    };
    let source = NativeVideoSource::new(
        VideoResolution {
            width: 1920,
            height: 1080,
        },
        true,
    );
    let track =
        LocalVideoTrack::create_video_track("schermo", RtcVideoSource::Native(source.clone()));
    let Some((capture, label)) = ScreenCapture::start(source, chosen) else {
        sink(CallEvent::Warning(
            "Condivisione annullata o non disponibile".into(),
        ));
        ended();
        return None;
    };
    let options = TrackPublishOptions {
        source: TrackSource::Screenshare,
        simulcast: false,
        ..Default::default()
    };
    match room
        .local_participant()
        .publish_track(LocalTrack::Video(track), options)
        .await
    {
        Ok(publication) => {
            sink(CallEvent::ScreenShareStarted {
                window: chosen.is_some_and(|c| c.window),
                label,
            });
            Some(ScreenPublication {
                sid: publication.sid(),
                _capture: capture,
            })
        }
        Err(e) => {
            sink(CallEvent::Warning(format!(
                "condivisione schermo non riuscita: {e}"
            )));
            ended();
            None
        }
    }
}

/// Screens and windows that can be shared, for the "what to share" list.
/// Trillo's own windows are left out: sharing them is an endless mirror.
fn list_screen_options() -> Vec<ScreenOption> {
    let mut options = vec![];
    for window in [false, true] {
        let kind = if window {
            DesktopCaptureSourceType::Window
        } else {
            DesktopCaptureSourceType::Screen
        };
        let Some(capturer) = DesktopCapturer::new(DesktopCapturerOptions::new(kind)) else {
            continue;
        };
        for (i, source) in capturer.get_source_list().into_iter().enumerate() {
            let title = source.title();
            if window && (title.trim().is_empty() || crate::is_own_window(&title)) {
                continue;
            }
            options.push(ScreenOption {
                source: ScreenSource {
                    window,
                    id: source.id(),
                },
                label: if window {
                    title
                } else {
                    format!("Schermo {}", i + 1)
                },
                thumbnail: None,
            });
        }
    }
    options
}

/// Most windows given a picture in the list; the rest show an icon.
const MAX_WINDOW_PICTURES: usize = 24;

/// Takes one small picture of each window in `options`.
fn with_window_pictures(mut options: Vec<ScreenOption>) -> Vec<ScreenOption> {
    for option in options
        .iter_mut()
        .filter(|o| o.source.window)
        .take(MAX_WINDOW_PICTURES)
    {
        option.thumbnail = window_picture(option.source.id);
    }
    options
}

/// One frame of a window, shrunk. A capturer can need a few tries before
/// its first frame, so it gets five.
fn window_picture(id: u64) -> Option<Thumbnail> {
    let mut capturer = DesktopCapturer::new(DesktopCapturerOptions::new(
        DesktopCaptureSourceType::Window,
    ))?;
    let source = capturer
        .get_source_list()
        .into_iter()
        .find(|s| s.id() == id)?;
    let (tx, rx) = std::sync::mpsc::channel::<Option<Thumbnail>>();
    capturer.start_capture(Some(source), move |result| {
        if let Ok(frame) = result {
            let _ = tx.send(Thumbnail::from_bgra(
                frame.data(),
                frame.width() as u32,
                frame.height() as u32,
                frame.stride() as usize,
            ));
        }
    });
    for _ in 0..5 {
        capturer.capture_frame();
        if let Ok(picture) = rx.recv_timeout(Duration::from_millis(80)) {
            return picture;
        }
    }
    None
}

/// Captures a screen or a window on its own thread at about 15 frames per
/// second. It sends no preview to our own window (see
/// [`CallEvent::ScreenShareStarted`]).
struct ScreenCapture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ScreenCapture {
    /// Returns the capture and a label for what it captures.
    fn start(source: NativeVideoSource, chosen: Option<ScreenSource>) -> Option<(Self, String)> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Option<String>>();
        let thread = std::thread::Builder::new()
            .name("trillo-screen".into())
            .spawn(move || {
                let kind = match chosen {
                    Some(c) if c.window => DesktopCaptureSourceType::Window,
                    Some(_) => DesktopCaptureSourceType::Screen,
                    // On Linux "Generic" goes through the xdg-desktop-portal,
                    // which works on Wayland (KDE Plasma) and lets the person
                    // choose a screen or a window.
                    #[cfg(target_os = "linux")]
                    None => DesktopCaptureSourceType::Generic,
                    #[cfg(not(target_os = "linux"))]
                    None => DesktopCaptureSourceType::Screen,
                };
                let mut options = DesktopCapturerOptions::new(kind);
                options.set_include_cursor(true);
                let Some(mut capturer) = DesktopCapturer::new(options) else {
                    let _ = ready_tx.send(None);
                    return;
                };
                let (pick, label) = match chosen {
                    Some(c) => {
                        let list = capturer.get_source_list();
                        let Some(i) = list.iter().position(|s| s.id() == c.id) else {
                            // The window was closed in the meantime.
                            let _ = ready_tx.send(None);
                            return;
                        };
                        let label = if c.window {
                            list[i].title()
                        } else {
                            format!("Schermo {}", i + 1)
                        };
                        (Some(list[i].clone()), label)
                    }
                    #[cfg(target_os = "linux")]
                    None => (None, String::new()),
                    #[cfg(not(target_os = "linux"))]
                    None => (capturer.get_source_list().into_iter().next(), String::new()),
                };

                capturer.start_capture(pick, move |result| {
                    let Ok(frame) = result else { return };
                    let (w, h) = (frame.width() as u32, frame.height() as u32);
                    if w == 0 || h == 0 {
                        return;
                    }
                    let mut buffer = I420Buffer::new(w, h);
                    let (sy, su, sv) = buffer.strides();
                    let (y, u, v) = buffer.data_mut();
                    // Desktop frames are BGRA in memory, libyuv calls it "ARGB".
                    yuv_helper::argb_to_i420(
                        frame.data(),
                        frame.stride(),
                        y,
                        sy,
                        u,
                        su,
                        v,
                        sv,
                        w as i32,
                        h as i32,
                    );
                    source
                        .capture_frame(&RtcVideoFrame::new(VideoRotation::VideoRotation0, buffer));
                });
                let _ = ready_tx.send(Some(label));
                while !flag.load(Ordering::Relaxed) {
                    capturer.capture_frame();
                    std::thread::sleep(Duration::from_millis(66));
                }
            })
            .ok()?;
        match ready_rx.recv().ok().flatten() {
            Some(label) => Some((
                Self {
                    stop,
                    thread: Some(thread),
                },
                label,
            )),
            None => {
                let _ = thread.join();
                None
            }
        }
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

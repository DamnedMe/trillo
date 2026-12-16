//! Offline demo call: four simulated colleagues plus your own camera.
//!
//! It produces the same [`CallEvent`]s as a real call, so the interface can
//! be judged (smoothness, layout, glass) without any server.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::synth::{Generator, Pattern};
use crate::{
    CallCommand, CallEvent, CallHandle, EventSink, LOCAL_ID, LocalVideo, ScreenOption,
    ScreenSource, Thumbnail, VideoFrame, VideoKind,
};

/// Simulated colleagues: id, name, backdrop hue.
pub const COLLEAGUES: [(&str, &str, f32); 4] = [
    ("giulia", "Giulia Ferri", 205.0),
    ("marco", "Marco Bassi", 150.0),
    ("luca", "Luca Moretti", 28.0),
    ("dario", "Dario Testa", 280.0),
];

#[derive(Default)]
struct DemoState {
    local_video: Option<LocalVideo>,
    sharing: bool,
    remote: Vec<Generator>,
    speaker_thread_stop: Option<Arc<std::sync::atomic::AtomicBool>>,
}

/// Starts the demo call. Events go to `sink`; commands come through the handle.
/// The webcam is opened only when `camera` is on.
pub fn start(sink: EventSink, camera: bool) -> CallHandle {
    let state = Arc::new(Mutex::new(DemoState::default()));
    sink(CallEvent::Connected);

    {
        let mut st = state.lock().unwrap();
        for (i, (id, name, hue)) in COLLEAGUES.iter().enumerate() {
            sink(CallEvent::ParticipantJoined {
                id: id.to_string(),
                name: name.to_string(),
            });
            let sink = sink.clone();
            let id = id.to_string();
            st.remote.push(Generator::start(
                Pattern::Person {
                    hue: *hue,
                    seed: i as u32,
                },
                Box::new(move |width, height, rgba| {
                    sink(CallEvent::Video(VideoFrame {
                        participant: id.clone(),
                        kind: VideoKind::Camera,
                        width,
                        height,
                        rgba,
                    }))
                }),
            ));
        }
        sink(CallEvent::MicMuted {
            participant: "dario".into(),
            muted: true,
        });
        if camera {
            st.local_video = local_camera(&sink);
        }
        st.speaker_thread_stop = Some(start_speaker_rotation(sink.clone()));
    }

    CallHandle::new(move |command| {
        let mut st = state.lock().unwrap();
        match command {
            CallCommand::SetCamera(true) if st.local_video.is_none() => {
                st.local_video = local_camera(&sink);
            }
            CallCommand::SetCamera(false) => {
                if st.local_video.take().is_some() {
                    sink(CallEvent::VideoEnded {
                        participant: LOCAL_ID.into(),
                        kind: VideoKind::Camera,
                    });
                }
            }
            CallCommand::ListScreens => {
                let sink = sink.clone();
                std::thread::spawn(move || {
                    let options = demo_screen_options();
                    sink(CallEvent::ScreenOptions(options.clone()));
                    // Pictures arrive a moment later, as in a real call.
                    std::thread::sleep(Duration::from_millis(400));
                    sink(CallEvent::ScreenOptions(with_demo_pictures(options)));
                });
            }
            CallCommand::ShareScreen(source) if !st.sharing => {
                st.sharing = true;
                let label = match source {
                    Some(source) => demo_screen_options()
                        .into_iter()
                        .find(|o| o.source == source)
                        .map(|o| o.label)
                        .unwrap_or_default(),
                    None => String::new(),
                };
                sink(CallEvent::ScreenShareStarted {
                    window: source.is_some_and(|s| s.window),
                    label,
                });
            }
            CallCommand::StopScreenShare => {
                if std::mem::take(&mut st.sharing) {
                    sink(CallEvent::VideoEnded {
                        participant: LOCAL_ID.into(),
                        kind: VideoKind::Screen,
                    });
                }
            }
            CallCommand::SetMicrophone(on) => {
                sink(CallEvent::MicMuted {
                    participant: LOCAL_ID.into(),
                    muted: !on,
                });
            }
            CallCommand::Leave => {
                if let Some(stop) = st.speaker_thread_stop.take() {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                *st = DemoState::default();
                sink(CallEvent::Disconnected {
                    reason: "Hai lasciato la chiamata".into(),
                });
            }
            _ => {}
        }
    })
}

/// What a demo call offers to share: two screens and a few windows.
fn demo_screen_options() -> Vec<ScreenOption> {
    let screens = ["Schermo 1", "Schermo 2"];
    let windows = [
        "Preventivo 2027.xlsx - Excel",
        "Posta in arrivo - Outlook",
        "Trillo · Videochiamata",
        "Progetto Trillo - Visual Studio Code",
    ];
    let screens = screens.iter().enumerate().map(|(i, label)| ScreenOption {
        source: ScreenSource {
            window: false,
            id: i as u64,
        },
        label: label.to_string(),
        thumbnail: None,
    });
    let windows = windows
        .iter()
        .filter(|title| !crate::is_own_window(title))
        .enumerate()
        .map(|(i, label)| ScreenOption {
            source: ScreenSource {
                window: true,
                id: 100 + i as u64,
            },
            label: label.to_string(),
            thumbnail: None,
        });
    screens.chain(windows).collect()
}

/// Drawn stand-ins for window pictures: a title bar and a few blocks.
fn with_demo_pictures(mut options: Vec<ScreenOption>) -> Vec<ScreenOption> {
    let tints = [[22u8, 163, 74], [37, 99, 235], [124, 58, 237]];
    for (n, option) in options.iter_mut().filter(|o| o.source.window).enumerate() {
        let (w, h) = (1280u32, 800u32);
        let tint = tints[n % tints.len()];
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let c = if y < 90 {
                    tint
                } else if (x / 160 + y / 120 + n as u32).is_multiple_of(3)
                    && x % 160 > 16
                    && y % 120 > 16
                {
                    [70, 70, 78]
                } else {
                    [235, 235, 240]
                };
                bgra[i..i + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
            }
        }
        option.thumbnail = Thumbnail::from_bgra(&bgra, w, h, (w * 4) as usize);
    }
    options
}

fn local_camera(sink: &EventSink) -> Option<LocalVideo> {
    let frames = sink.clone();
    let video = crate::start_local_video(move |width, height, rgba| {
        let sink = &frames;
        sink(CallEvent::Video(VideoFrame {
            participant: LOCAL_ID.into(),
            kind: VideoKind::Camera,
            width,
            height,
            rgba,
        }))
    });
    match video {
        Ok(video) => Some(video),
        Err(why) => {
            sink(CallEvent::Warning(why));
            None
        }
    }
}

/// Pretends that colleagues take turns talking.
fn start_speaker_rotation(sink: EventSink) -> Arc<std::sync::atomic::AtomicBool> {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::Builder::new()
        .name("trillo-demo-speakers".into())
        .spawn(move || {
            let order = ["giulia", "marco", "", "luca", "giulia"];
            let mut i = 0usize;
            while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                let who = order[i % order.len()];
                let participants = if who.is_empty() {
                    vec![]
                } else {
                    vec![who.to_string()]
                };
                sink(CallEvent::Speaking { participants });
                i += 1;
                std::thread::sleep(Duration::from_millis(2600));
            }
        })
        .expect("spawn speaker thread");
    stop
}

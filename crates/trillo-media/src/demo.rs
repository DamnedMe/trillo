//! Offline demo call: four simulated colleagues plus your own camera.
//!
//! It produces the same [`CallEvent`]s as a real call, so the interface can
//! be judged (smoothness, layout, glass) without any server.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::synth::{Generator, Pattern};
use crate::{
    CallCommand, CallEvent, CallHandle, EventSink, LOCAL_ID, LocalVideo, ScreenOption,
    ScreenSource, VideoFrame, VideoKind,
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
pub fn start(sink: EventSink) -> CallHandle {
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
        st.local_video = local_camera(&sink);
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
                sink(CallEvent::ScreenOptions(demo_screen_options()));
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
        });
    screens.chain(windows).collect()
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
    if video.is_none() {
        sink(CallEvent::Warning(
            "Nessuna webcam trovata: gli altri vedono le tue iniziali".into(),
        ));
    }
    video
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

//! Glue between the call (trillo-media) and the Slint window.
//!
//! Media events arrive on background threads. Video frames are turned into
//! pixel buffers there, then handed to the UI thread with at most one
//! pending update per video, so a slow frame never piles up a queue.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{
    Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel,
};
use trillo_media::{
    CallCommand, CallEvent, CallHandle, EventSink, LOCAL_ID, ScreenOption, VideoKind,
};

use crate::config::{Config, Mode};
use crate::{CallWindow, Person, ShareChoice, Tile};

type VideoKey = (String, VideoKind);

/// Latest frame of each video, waiting for the UI thread.
#[derive(Default)]
struct PendingFrames {
    frames: Mutex<HashMap<VideoKey, SharedPixelBuffer<Rgba8Pixel>>>,
}

struct Participant {
    id: String,
    name: String,
    muted: bool,
    speaking: bool,
    hand: bool,
    camera: Option<Image>,
    screen: Option<Image>,
}

/// Call state owned by the UI thread.
struct UiCall {
    /// Keeps the window alive while the event loop runs.
    strong: CallWindow,
    window: slint::Weak<CallWindow>,
    participants: Vec<Participant>,
    tiles: Rc<VecModel<Tile>>,
    people: Rc<VecModel<Person>>,
    keys: Vec<VideoKey>,
    started: Option<Instant>,
    /// The chat whose call this is (calls started from a chat), and when I
    /// got in: told to the chat when I leave, for the call history.
    chat: Option<String>,
    joined_ms: Option<i64>,
    clock: slint::Timer,
    toast_timer: slint::Timer,
    handle: Option<CallHandle>,
    generation: u64,
    /// The list offered by the "what to share" dialog.
    share_options: Vec<ScreenOption>,
    /// Ask what to share in our own dialog (Windows, demo). On Linux the
    /// system portal asks instead.
    use_picker: bool,
}

/// Bumped for every call started, so late events of a call that was left
/// (or of a window that was replaced) never reach the current one.
static GENERATION: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static CALL: RefCell<Option<UiCall>> = const { RefCell::new(None) };
}

/// Opens a call window for `config` and starts the call. A call window that
/// is already open (after "Impostazioni") is closed once the new one shows.
pub fn open(config: Config) -> anyhow::Result<()> {
    let window = CallWindow::new()?;
    crate::identity::name_windows();
    window.set_dark(config.dark);
    window.set_call_title(SharedString::from(match (&config.mode, &config.title) {
        (Mode::Demo, _) => "Team Prodotto · demo".to_string(),
        (_, Some(title)) => title.clone(),
        _ => room_title(&config.room),
    }));
    window.set_encrypted(config.frame_key().is_some());

    let tiles = Rc::new(VecModel::<Tile>::default());
    let people = Rc::new(VecModel::<Person>::default());
    window.set_tiles(ModelRc::from(tiles.clone()));
    window.set_people(ModelRc::from(people.clone()));

    window.show()?;
    let previous = CALL.with(|c| c.borrow_mut().take());
    if let Some(mut previous) = previous {
        previous.tell_left();
        if let Some(handle) = &previous.handle {
            handle.send(CallCommand::Leave);
        }
        let _ = previous.strong.hide();
    }
    CALL.with(|c| {
        *c.borrow_mut() = Some(UiCall {
            strong: window.clone_strong(),
            window: window.as_weak(),
            participants: vec![],
            tiles,
            people,
            keys: vec![],
            started: None,
            chat: matches!(config.mode, Mode::Direct { .. }).then(|| config.room.clone()),
            joined_ms: None,
            clock: slint::Timer::default(),
            toast_timer: slint::Timer::default(),
            handle: None,
            generation: 0,
            share_options: vec![],
            use_picker: false,
        })
    });

    let config = Rc::new(config);
    start_call(&window, &config);

    let w = window.as_weak();
    window.on_toggle_mic(move || {
        let Some(w) = w.upgrade() else { return };
        let on = !w.get_mic_on();
        w.set_mic_on(on);
        send(CallCommand::SetMicrophone(on));
    });
    let w = window.as_weak();
    window.on_toggle_camera(move || {
        let Some(w) = w.upgrade() else { return };
        let on = !w.get_camera_on();
        w.set_camera_on(on);
        send(CallCommand::SetCamera(on));
    });
    let w = window.as_weak();
    window.on_toggle_share(move || {
        let Some(w) = w.upgrade() else { return };
        if w.get_sharing() {
            w.set_sharing(false);
            send(CallCommand::StopScreenShare);
        } else if with_call(|call| call.use_picker).unwrap_or(false) {
            w.set_share_screens(ModelRc::default());
            w.set_share_windows(ModelRc::default());
            w.set_share_loading(true);
            w.set_picker_open(true);
            send(CallCommand::ListScreens);
        } else {
            w.set_sharing(true);
            send(CallCommand::ShareScreen(None));
        }
    });
    let w = window.as_weak();
    window.on_pick_share(move |index| {
        let Some(w) = w.upgrade() else { return };
        w.set_picker_open(false);
        let source = with_call(|call| {
            call.share_options
                .get(index as usize)
                .map(|option| option.source)
        })
        .flatten();
        if let Some(source) = source {
            w.set_sharing(true);
            send(CallCommand::ShareScreen(Some(source)));
        }
    });
    let w = window.as_weak();
    window.on_toggle_hand(move || {
        let Some(w) = w.upgrade() else { return };
        let up = !w.get_hand_up();
        w.set_hand_up(up);
        with_call(|call| {
            if let Some(p) = call.participants.iter_mut().find(|p| p.id == LOCAL_ID) {
                p.hand = up;
            }
            call.refresh();
        });
    });
    window.on_leave(|| {
        with_call(UiCall::tell_left);
        send(CallCommand::Leave);
    });
    let from_chat = crate::chat::is_open();
    window.set_from_chat(from_chat);
    window.on_close_window(move || {
        if from_chat {
            // Back to the chat: only this window goes. It is dropped after
            // this callback returns, not from inside it.
            with_call(UiCall::tell_left);
            send(CallCommand::Leave);
            with_call(|call| {
                let _ = call.strong.hide();
            });
            let _ = slint::invoke_from_event_loop(|| {
                CALL.with(|c| c.borrow_mut().take());
                // The main window may be closed: then Trillo ends here,
                // unless it stays in the icon next to the clock.
                crate::chat::quit_if_idle();
            });
        } else {
            let _ = slint::quit_event_loop();
        }
    });
    // The system's X does what ours does: leave and close.
    let w = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(w) = w.upgrade() {
            w.invoke_close_window();
        }
        slint::CloseRequestResponse::HideWindow
    });
    let w = window.as_weak();
    let cfg = config.clone();
    window.on_rejoin(move || {
        let Some(w) = w.upgrade() else { return };
        w.set_ended(false);
        start_call(&w, &cfg);
    });
    let cfg = config.clone();
    window.on_open_settings(move || {
        let settings = crate::settings::Settings::from_config(&cfg);
        if let Err(e) = crate::setup::open(settings, true) {
            tracing::error!("impostazioni non aperte: {e}");
        }
    });
    Ok(())
}

/// Whether a call window is open.
pub fn is_open() -> bool {
    CALL.with(|c| c.try_borrow().map_or(true, |c| c.is_some()))
}

/// Leaves the call, if any. Called once the event loop has ended.
pub fn shutdown() {
    with_call(UiCall::tell_left);
    send(CallCommand::Leave);
}

/// Asks the server for a call token.
fn request_token(
    server: &str,
    secret: &str,
    config: &Config,
) -> Result<trillo_protocol::CallTokenResponse, ureq::Error> {
    let request = trillo_protocol::CallTokenRequest {
        room: config.room.clone(),
        identity: identity_for(&config.name),
        display_name: config.name.clone(),
    };
    ureq::post(format!("{server}{}", trillo_protocol::CALL_TOKEN_PATH))
        .header(trillo_protocol::TEAM_SECRET_HEADER, secret)
        .send_json(&request)
        .and_then(|mut res| {
            res.body_mut()
                .read_json::<trillo_protocol::CallTokenResponse>()
        })
}

/// Checks that the server answers and accepts the team code. Blocking:
/// call it from a background thread.
pub fn check_server(config: &Config) -> Result<(), String> {
    match &config.mode {
        Mode::Server { url, secret } => request_token(url, secret, config)
            .map(|_| ())
            .map_err(|e| server_error_text(&e)),
        _ => Ok(()),
    }
}

fn room_title(room: &str) -> String {
    let mut chars = room.chars();
    match chars.next() {
        Some(first) => first
            .to_uppercase()
            .chain(chars)
            .collect::<String>()
            .replace('-', " "),
        None => "Chiamata".into(),
    }
}

fn with_call<R>(f: impl FnOnce(&mut UiCall) -> R) -> Option<R> {
    CALL.with(|c| c.borrow_mut().as_mut().map(f))
}

/// Like [`with_call`], but only while call `generation` is the current one.
fn with_current_call<R>(generation: u64, f: impl FnOnce(&mut UiCall) -> R) -> Option<R> {
    CALL.with(|c| {
        c.borrow_mut()
            .as_mut()
            .filter(|call| call.generation == generation)
            .map(f)
    })
}

fn send(command: CallCommand) {
    let handle = with_call(|call| call.handle.clone()).flatten();
    if let Some(handle) = handle {
        handle.send(command);
    }
}

fn start_call(window: &CallWindow, config: &Config) {
    window.set_mic_on(true);
    window.set_camera_on(config.camera);
    window.set_sharing(false);
    window.set_picker_open(false);
    window.set_hand_up(false);
    window.set_focus_mode(false);
    window.set_featured(0);
    window.set_elapsed("00:00".into());
    with_call(|call| {
        call.participants = vec![Participant {
            id: LOCAL_ID.into(),
            name: config.name.clone(),
            muted: false,
            speaking: false,
            hand: false,
            camera: None,
            screen: None,
        }];
        call.started = None;
        call.use_picker = cfg!(windows)
            || matches!(config.mode, Mode::Demo)
            || std::env::var("TRILLO_SCREEN_PICKER").is_ok_and(|v| v == "1");
        call.refresh();
    });

    let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    with_call(|call| call.generation = generation);
    let sink = make_sink(generation);
    let handle = match &config.mode {
        Mode::Demo => Some(trillo_media::demo::start(sink, config.camera)),
        Mode::Server { url, secret } => {
            window.set_status("Connessione in corso…".into());
            connect_via_server(
                url.clone(),
                secret.clone(),
                config.clone(),
                sink,
                generation,
            );
            None
        }
        Mode::Direct { url, token } => {
            window.set_status("Connessione in corso…".into());
            connect_livekit(url.clone(), token.clone(), config, sink)
        }
    };
    with_call(|call| call.handle = handle);
}

/// Asks trillo-server for a token on a background thread, then joins.
fn connect_via_server(
    server: String,
    secret: String,
    config: Config,
    sink: EventSink,
    generation: u64,
) {
    std::thread::spawn(move || {
        let answer = request_token(&server, &secret, &config);
        match answer {
            Ok(token) => {
                let handle = connect_livekit(token.url, token.token, &config, sink);
                let _ = slint::invoke_from_event_loop(move || {
                    let stale = with_current_call(generation, |call| call.handle = handle.clone());
                    if stale.is_none() {
                        // The user left or reconfigured while we were connecting.
                        if let Some(handle) = handle {
                            handle.send(CallCommand::Leave);
                        }
                    }
                });
            }
            Err(e) => sink(CallEvent::Disconnected {
                reason: server_error_text(&e),
            }),
        }
    });
}

/// Explains a failed token request in words the user can act on.
fn server_error_text(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(401) => "codice del team errato".into(),
        ureq::Error::StatusCode(400) => "nome o stanza non validi".into(),
        ureq::Error::StatusCode(code) => format!("il server ha risposto con errore {code}"),
        other => format!("server non raggiungibile ({other}): controlla l'indirizzo"),
    }
}

#[cfg(feature = "livekit")]
fn connect_livekit(
    url: String,
    token: String,
    config: &Config,
    sink: EventSink,
) -> Option<CallHandle> {
    let e2ee_key = config.frame_key();
    Some(trillo_media::livekit_call::connect(
        trillo_media::livekit_call::ConnectOptions {
            url,
            token,
            e2ee_key,
            camera: config.camera,
        },
        sink,
    ))
}

#[cfg(not(feature = "livekit"))]
fn connect_livekit(
    _url: String,
    _token: String,
    _config: &Config,
    sink: EventSink,
) -> Option<CallHandle> {
    sink(CallEvent::Disconnected {
        reason: trillo_media::MediaError::LiveKitDisabled.to_string(),
    });
    None
}

/// A stable id from the display name, until accounts exist (phase 3).
fn identity_for(name: &str) -> String {
    let base: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    format!("{base}@{}", host.to_lowercase())
}

fn make_sink(generation: u64) -> EventSink {
    let pending = Arc::new(PendingFrames::default());
    Arc::new(move |event| match event {
        CallEvent::Video(frame) => {
            if frame.rgba.len() != (frame.width * frame.height * 4) as usize {
                return;
            }
            let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                &frame.rgba,
                frame.width,
                frame.height,
            );
            let key = (frame.participant, frame.kind);
            let first = pending
                .frames
                .lock()
                .unwrap()
                .insert(key.clone(), buffer)
                .is_none();
            if first {
                let pending = pending.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let buffer = pending.frames.lock().unwrap().remove(&key);
                    if let Some(buffer) = buffer {
                        with_current_call(generation, |call| {
                            call.set_video(&key, Some(Image::from_rgba8(buffer)))
                        });
                    }
                });
            }
        }
        CallEvent::Traffic { bytes, seconds } => {
            let _ =
                slint::invoke_from_event_loop(move || crate::chat::call_traffic(bytes, seconds));
        }
        other => {
            let _ = slint::invoke_from_event_loop(move || {
                with_current_call(generation, |call| call.apply(other));
            });
        }
    })
}

impl UiCall {
    /// Tells the chat I was in its call, once per time I got in.
    fn tell_left(&mut self) {
        if let (Some(chat), Some(joined_ms)) = (&self.chat, self.joined_ms.take()) {
            crate::chat::call_left(chat, joined_ms, crate::engine::now_ms());
        }
    }

    fn apply(&mut self, event: CallEvent) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        match event {
            CallEvent::Connected => {
                window.set_status("".into());
                self.started = Some(Instant::now());
                if self.joined_ms.is_none() {
                    let now = crate::engine::now_ms();
                    self.joined_ms = Some(now);
                    if let Some(chat) = &self.chat {
                        crate::chat::call_joined(chat, now);
                    }
                }
                let weak = self.window.clone();
                self.clock.start(
                    slint::TimerMode::Repeated,
                    Duration::from_secs(1),
                    move || {
                        let elapsed = with_call(|c| c.started.map(|s| s.elapsed())).flatten();
                        if let (Some(w), Some(e)) = (weak.upgrade(), elapsed) {
                            let s = e.as_secs();
                            let text = if s >= 3600 {
                                format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
                            } else {
                                format!("{:02}:{:02}", s / 60, s % 60)
                            };
                            w.set_elapsed(text.into());
                        }
                    },
                );
            }
            CallEvent::ParticipantJoined { id, name } => {
                if !self.participants.iter().any(|p| p.id == id) {
                    self.participants.push(Participant {
                        id,
                        name,
                        muted: false,
                        speaking: false,
                        hand: false,
                        camera: None,
                        screen: None,
                    });
                }
            }
            CallEvent::ParticipantLeft { id } => self.participants.retain(|p| p.id != id),
            CallEvent::VideoEnded { participant, kind } => {
                if participant == LOCAL_ID && kind == VideoKind::Screen {
                    window.set_sharing(false);
                }
                self.set_video(&(participant, kind), None);
                return;
            }
            CallEvent::ScreenShareStarted {
                window: is_window,
                label,
            } => {
                window.set_share_is_window(is_window);
                window.set_share_label(label.into());
                window.set_share_bar_hidden(false);
                window.set_sharing(true);
                return;
            }
            CallEvent::ScreenOptions(options) => {
                let choices = |windows: bool| {
                    let list: Vec<ShareChoice> = options
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| o.source.window == windows)
                        .map(|(i, o)| ShareChoice {
                            label: o.label.clone().into(),
                            index: i as i32,
                            has_thumb: o.thumbnail.is_some(),
                            thumb: o
                                .thumbnail
                                .as_ref()
                                .map(|t| {
                                    Image::from_rgba8(SharedPixelBuffer::clone_from_slice(
                                        &t.rgba, t.width, t.height,
                                    ))
                                })
                                .unwrap_or_default(),
                        })
                        .collect();
                    ModelRc::new(VecModel::from(list))
                };
                window.set_share_screens(choices(false));
                window.set_share_windows(choices(true));
                window.set_share_loading(false);
                self.share_options = options;
                return;
            }
            CallEvent::MicMuted { participant, muted } => {
                if let Some(p) = self.participants.iter_mut().find(|p| p.id == participant) {
                    p.muted = muted;
                }
            }
            CallEvent::Speaking { participants } => {
                for p in &mut self.participants {
                    p.speaking = participants.contains(&p.id);
                }
            }
            CallEvent::Warning(text) => {
                tracing::warn!("{text}");
                window.set_toast(text.into());
                let weak = self.window.clone();
                self.toast_timer.start(
                    slint::TimerMode::SingleShot,
                    Duration::from_secs(5),
                    move || {
                        if let Some(w) = weak.upgrade() {
                            w.set_toast("".into());
                        }
                    },
                );
            }
            CallEvent::Disconnected { reason } => {
                self.tell_left();
                self.clock.stop();
                self.handle = None;
                window.set_status("".into());
                window.set_end_reason(reason.into());
                window.set_ended(true);
            }
            // Handled in `make_sink`, even after the window is gone.
            CallEvent::Traffic { .. } | CallEvent::Video(_) => {}
        }
        self.refresh();
    }

    fn set_video(&mut self, key: &VideoKey, image: Option<Image>) {
        let Some(p) = self.participants.iter_mut().find(|p| p.id == key.0) else {
            return;
        };
        let had = match key.1 {
            VideoKind::Camera => std::mem::replace(&mut p.camera, image.clone()).is_some(),
            VideoKind::Screen => std::mem::replace(&mut p.screen, image.clone()).is_some(),
        };
        // A new frame for a tile that already shows video: update that row only.
        if had
            && image.is_some()
            && let Some(row) = self.keys.iter().position(|k| k == key)
            && let Some(mut tile) = slint::Model::row_data(&*self.tiles, row)
        {
            tile.video = image.unwrap();
            slint::Model::set_row_data(&*self.tiles, row, tile);
            return;
        }
        self.refresh();
    }

    /// Rebuilds tiles and the people list from the participants.
    fn refresh(&mut self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let mut keys = vec![];
        let mut tiles = vec![];
        // Shared screens first: they are what people look at. Your own is
        // never shown: the call window would capture itself (a bar says it).
        for p in &self.participants {
            if let Some(screen) = &p.screen {
                keys.push((p.id.clone(), VideoKind::Screen));
                tiles.push(Tile {
                    id: p.id.clone().into(),
                    name: if p.id == LOCAL_ID {
                        "Il tuo schermo".into()
                    } else {
                        format!("Schermo di {}", self.short_name(p)).into()
                    },
                    initials: initials(&p.name).into(),
                    hue: hue_for(&p.id),
                    video: screen.clone(),
                    has_video: true,
                    muted: false,
                    speaking: false,
                    hand: false,
                    is_local: p.id == LOCAL_ID,
                    is_screen: true,
                });
            }
        }
        for p in &self.participants {
            keys.push((p.id.clone(), VideoKind::Camera));
            tiles.push(Tile {
                id: p.id.clone().into(),
                name: self.short_name(p).into(),
                initials: initials(&p.name).into(),
                hue: hue_for(&p.id),
                video: p.camera.clone().unwrap_or_default(),
                has_video: p.camera.is_some(),
                muted: p.muted,
                speaking: p.speaking,
                hand: p.hand,
                is_local: p.id == LOCAL_ID,
                is_screen: false,
            });
        }
        // Only other people's screens go big by themselves: yours is a card.
        let remote_screen = |k: &&VideoKey| k.1 == VideoKind::Screen && k.0 != LOCAL_ID;
        let screens_before = self.keys.iter().filter(remote_screen).count();
        let screens_now = keys.iter().filter(remote_screen).count();
        if keys == self.keys {
            for (row, tile) in tiles.into_iter().enumerate() {
                slint::Model::set_row_data(&*self.tiles, row, tile);
            }
        } else {
            self.tiles.set_vec(tiles);
            self.keys = keys;
        }
        // A new shared screen goes big automatically.
        if screens_now > screens_before {
            window.set_featured(0);
            window.set_focus_mode(true);
        } else if screens_now < screens_before {
            window.set_focus_mode(false);
        }
        let people: Vec<Person> = self
            .participants
            .iter()
            .map(|p| Person {
                name: p.name.clone().into(),
                initials: initials(&p.name).into(),
                hue: hue_for(&p.id),
                muted: p.muted,
                is_local: p.id == LOCAL_ID,
            })
            .collect();
        self.people.set_vec(people);
    }

    fn short_name(&self, p: &Participant) -> String {
        if p.id == LOCAL_ID {
            "Tu".into()
        } else {
            p.name
                .split_whitespace()
                .next()
                .unwrap_or(&p.name)
                .to_string()
        }
    }
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// A soft, stable colour for each person.
fn hue_for(id: &str) -> Color {
    let hash = id
        .bytes()
        .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let hue = (hash % 360) as f32;
    let (r, g, b) = hsl_to_rgb(hue, 0.42, 0.56);
    Color::from_rgb_u8(r, g, b)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f32| ((v + m) * 255.0).round() as u8;
    (to(r), to(g), to(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_take_two_words() {
        assert_eq!(initials("Luca Moretti"), "LM");
        assert_eq!(initials("sara"), "S");
        assert_eq!(initials("Anna Maria Rossi"), "AM");
    }

    #[test]
    fn room_title_is_readable() {
        assert_eq!(room_title("team-prodotto"), "Team prodotto");
    }

    #[test]
    fn identity_is_lowercase_and_safe() {
        assert!(identity_for("Luca Moretti").starts_with("luca-moretti@"));
    }
}

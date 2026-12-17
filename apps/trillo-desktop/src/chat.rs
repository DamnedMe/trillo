//! The main window: chat list, conversations side by side, widgets.
//!
//! This file only translates. The engine thread (`engine.rs`) owns the data
//! and sends whole lists; here they become Slint models, and the window's
//! callbacks become engine commands.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::Duration;

use chrono::{Datelike, Local, TimeZone};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};
use trillo_core::content::{Body, FileRef};
use trillo_core::store::{ChatSummary, Message, User};
use trillo_core::time::now_ms;
use trillo_core::trillo::{TRILLO_INTERVAL_MS, wait_left_ms};
use trillo_protocol::{Presence, api::ChatKind};

use crate::attach::{self, Clip, Source, Staged};
use crate::calendar::{self, Calendar, Ctx};
use crate::devices;
use crate::document::{Copied, Documents};
use crate::engine::{self, Command, Event, LinkJob, LinkStep, TextSink};
use crate::files;
use crate::links::{self, Fetched};
use crate::media::{self, Media};
use crate::notify;
use crate::opener;
use crate::settings::{self, Settings};
use crate::stickers::{self, Stickers};
use crate::voice::{self, Voice};
use crate::{
    Attachment, Cal, ChatItem, Colleague, Dev, Doc, Fil, FilePerson, FoundFile, LinkStrip,
    MainWindow, MessageItem, MessageMenu, OpenerRow, Opz, PaneData, PollOption, PollVoter,
    Reaction, SoundChoice, Stk, TrilloEntry, WidgetFile, WidgetLink,
};

#[path = "agents.rs"]
mod agents;
#[path = "calls.rs"]
mod calls;

/// Most chats on screen at once.
const MAX_PANES: usize = 4;

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

struct Pane {
    chat: String,
    raw: Vec<Message>,
    model: Rc<VecModel<MessageItem>>,
    /// The trilli of the chat: not in `raw`, they are counted on the bell.
    trilli_raw: Vec<Message>,
    /// The trilli of today, for the list under the bell.
    trilli: Rc<VecModel<TrilloEntry>>,
    /// The message answered (or edited) and the banner text.
    reply: Option<(String, String)>,
    /// The banner is an edit of my own message, not a reply.
    editing: bool,
    /// The first link of what is being typed, and whether its preview was
    /// taken away (it then leaves as a plain link).
    link: Option<(String, bool)>,
}

/// A link preview read on this computer while a message is typed.
enum Preview {
    Loading,
    Ready(Box<Fetched>, Image),
    Failed,
}

struct Ui {
    window: MainWindow,
    settings: Settings,
    engine: Option<Sender<Command>>,
    me: String,
    users: HashMap<String, User>,
    chats: Vec<ChatSummary>,
    search: String,
    /// The list shows the archived chats instead of the others.
    archive_view: bool,
    panes: Vec<Pane>,
    pane_model: Rc<VecModel<PaneData>>,
    chat_model: Rc<VecModel<ChatItem>>,
    reply_model: Rc<VecModel<SharedString>>,
    editing_model: Rc<VecModel<bool>>,
    colleague_model: Rc<VecModel<Colleague>>,
    voice: Voice,
    selected: HashSet<String>,
    trillo_wait_model: Rc<VecModel<f32>>,
    trillo_left_model: Rc<VecModel<i32>>,
    /// Redraws the trillo buttons while one is recharging.
    trillo_timer: slint::Timer,
    /// The day the trilli under the bells were counted for: at midnight
    /// they start again from zero.
    trilli_day: chrono::NaiveDate,
    toast_timer: slint::Timer,
    /// Hides the pill with the window's size.
    zoom_timer: slint::Timer,
    /// Chat whose call is being prepared (token and key).
    pending_call: Option<String>,
    /// A newer version, downloaded and ready to install.
    update: Option<crate::update::Ready>,
    /// A colleague to call as soon as the direct chat with them is open.
    pending_direct_call: Option<(String, bool)>,
    calendar: Calendar,
    stickers: Stickers,
    /// Photos and videos shown in the chats.
    media: Media,
    /// The photo or video open large over the window.
    viewing: Option<FileRef>,
    /// The video playing in that view.
    watch: crate::video::Watch,
    /// When that view opened: the clicks of a quick double or triple click
    /// that opened it land on it, and must not close it at once.
    viewer_since: std::time::Instant,
    /// The document read over the window.
    docs: Documents,
    /// Files downloaded with the arrow on their bubble: on the way, or
    /// where they went.
    saves: opener::Saved,
    /// Asks the engine how the link of a phone is going, once a second
    /// from the moment a code is out to the end.
    link_timer: slint::Timer,
    /// When the code on screen stops being good (milliseconds since 1970).
    link_expires: i64,
    /// What the code on screen says, for a phone that cannot scan it.
    link_address: String,
    /// Profile photos by their `avatar` id; `None` while it downloads or
    /// when it could not be had.
    photos: HashMap<String, Option<Image>>,
    /// Files waiting above the composer, by chat, until Invio.
    staged: HashMap<String, Vec<Staged>>,
    next_staged: i32,
    attach_model: Rc<VecModel<ModelRc<Attachment>>>,
    /// Link previews by address, read while typing (kept for the session).
    previews: HashMap<String, Preview>,
    link_model: Rc<VecModel<LinkStrip>>,
    /// While files are dragged over the window: which chat they would go to.
    drop_timer: slint::Timer,
    /// The chat of the list under the mouse during a drag, and since when.
    drag_chat: Option<(String, std::time::Instant)>,
    /// The Calls tab.
    calls: calls::CallHistory,
    /// The message that announced the call I am in, by chat, when known:
    /// told with my leaving, for the call history.
    call_ids: HashMap<String, String>,
    /// The widgets chosen on this computer, in order (see `widgets`).
    widget_order: Rc<VecModel<i32>>,
    /// Their heights on screen, to know where a dragged one lands.
    widget_heights: Vec<f32>,
    /// Lets a widget being taken away fade before it goes.
    widget_timer: slint::Timer,
    /// The search over the files of a chat.
    file_search: FileSearch,
    /// The window was closed and Trillo runs in the icon next to the clock
    /// (see `tray.rs`): nothing is on screen, so nothing is read.
    hidden: bool,
    /// The agents' server (MCP) and what agents propose.
    agents: agents::Agents,
}

/// The panel that searches the files of a chat (files.rs, global `Fil`).
#[derive(Default)]
struct FileSearch {
    chat: String,
    /// Its files, newest first, and the same as the search sees them.
    messages: Vec<Message>,
    entries: Vec<files::Entry>,
    /// The words inside the files, and the blobs already asked for.
    texts: files::Texts,
    asked: HashSet<String>,
    /// Blobs that could not be downloaded: asked again when the panel opens.
    failed: HashSet<String>,
    /// A message to bring into view once its chat shows it.
    pending_jump: Option<(String, String)>,
    jump_seq: i32,
}

/// Whether the main window is open (a call then returns to it when it ends).
pub fn is_open() -> bool {
    // Borrowed means the main window is busy calling us: it exists.
    UI.with(|u| u.try_borrow().map_or(true, |ui| ui.is_some()))
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|u| u.borrow_mut().as_mut().map(f))
}

/// From another thread: runs `f` on the window's thread, if the window is
/// still there.
/// A short note at the bottom of the window, from any thread.
pub fn notice(text: String) {
    post(move |ui| ui.toast(&text));
}

/// A drag out of the window was handed to the system: the window's own
/// press ends there (the system keeps the release), so the bubble it
/// started on does not stay pressed. Away from every bubble: no click.
pub fn drag_ended() {
    slint::Timer::single_shot(Duration::ZERO, || {
        with_ui(|ui| {
            let far = slint::LogicalPosition::new(-100_000.0, -100_000.0);
            let w = ui.window.window();
            w.dispatch_event(slint::platform::WindowEvent::PointerReleased {
                position: far,
                button: slint::platform::PointerEventButton::Left,
            });
            w.dispatch_event(slint::platform::WindowEvent::PointerExited);
        });
    });
}

fn post(f: impl FnOnce(&mut Ui) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        with_ui(f);
    });
}

/// Opens the main window with these settings and connects. Not
/// `visible`: started with the computer, Trillo waits in the icon next to
/// the clock and the window opens from there.
pub fn open(settings: Settings, visible: bool) -> anyhow::Result<()> {
    if with_ui(Ui::bring_back).is_some() {
        return Ok(());
    }
    let window = MainWindow::new()?;
    crate::identity::name_windows();
    window.set_dark(settings.dark);
    window
        .global::<Opz>()
        .set_archived_row(settings.archived_row);
    let zoom = crate::zoom::clamp(settings.zoom);
    window.global::<Opz>().set_zoom(zoom);
    // macOS keeps its own frame and traffic lights; elsewhere the window
    // buttons are part of the top bar.
    window.set_own_frame(!cfg!(target_os = "macos"));
    let pane_model = Rc::new(VecModel::<PaneData>::default());
    let chat_model = Rc::new(VecModel::<ChatItem>::default());
    let reply_model = Rc::new(VecModel::<SharedString>::default());
    let editing_model = Rc::new(VecModel::<bool>::default());
    let colleague_model = Rc::new(VecModel::<Colleague>::default());
    let trillo_wait_model = Rc::new(VecModel::<f32>::default());
    let trillo_left_model = Rc::new(VecModel::<i32>::default());
    window.set_trillo_waits(ModelRc::from(trillo_wait_model.clone()));
    window.set_trillo_lefts(ModelRc::from(trillo_left_model.clone()));
    window.set_panes(ModelRc::from(pane_model.clone()));
    window.set_chats(ModelRc::from(chat_model.clone()));
    window.set_reply_texts(ModelRc::from(reply_model.clone()));
    window.set_editing_panes(ModelRc::from(editing_model.clone()));
    window.set_colleagues(ModelRc::from(colleague_model.clone()));
    let attach_model = Rc::new(VecModel::<ModelRc<Attachment>>::default());
    window.set_attachments(ModelRc::from(attach_model.clone()));
    let link_model = Rc::new(VecModel::<LinkStrip>::default());
    window.set_link_strips(ModelRc::from(link_model.clone()));
    let chosen = crate::widgets::order(&settings.widgets);
    window.set_widget_hidden(ModelRc::new(VecModel::from(crate::widgets::hidden(
        &chosen,
    ))));
    let widget_order = Rc::new(VecModel::from(chosen));
    window.set_widget_order(ModelRc::from(widget_order.clone()));
    window.set_me_name(settings.name.clone().into());
    window.set_me_initials(initials(&settings.name).into());
    wire(&window);
    crate::picker::wire(&window, settings::data_dir().join("emoji-recenti.txt"));
    let stickers = Stickers::new(
        &window,
        settings::data_dir().join("adesivi"),
        &settings,
        |loaded| post(move |ui| ui.sticker_loaded(loaded)),
    );
    let media = Media::new(&window, |loaded| post(move |ui| ui.photo_loaded(loaded)));
    let watch = crate::video::Watch::new(window.as_weak(), || {
        with_ui(Ui::video_tick);
    });
    let docs = Documents::new(&window, |ready| post(move |ui| ui.docs.ready(ready)));
    let voice = Voice::new(&window);
    let agents = agents::Agents::new(&window, settings.agenti.clone());
    // The X (ours or the system's): to the icon next to the clock, or the end.
    window.window().on_close_requested(|| {
        with_ui(Ui::window_closed);
        slint::CloseRequestResponse::HideWindow
    });
    let keep_running = settings.keep_running;
    if visible {
        window.show()?;
    }
    if zoom != 100 {
        let w = window.as_weak();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            if let Some(w) = w.upgrade() {
                let used = crate::zoom::apply(w.window(), zoom);
                w.global::<Opz>().set_zoom(used);
            }
        });
    }

    UI.with(|u| {
        *u.borrow_mut() = Some(Ui {
            window: window.clone_strong(),
            settings,
            engine: None,
            me: String::new(),
            users: HashMap::new(),
            chats: vec![],
            search: String::new(),
            archive_view: false,
            panes: vec![],
            pane_model,
            chat_model,
            reply_model,
            editing_model,
            colleague_model,
            voice,
            selected: HashSet::new(),
            trillo_wait_model,
            trillo_left_model,
            trillo_timer: slint::Timer::default(),
            trilli_day: Local::now().date_naive(),
            calendar: Calendar::new()
                .remember_reminders(settings::data_dir().join("promemoria.txt")),
            toast_timer: slint::Timer::default(),
            zoom_timer: slint::Timer::default(),
            pending_call: None,
            update: None,
            pending_direct_call: None,
            stickers,
            media,
            docs,
            saves: opener::Saved::load(settings::data_dir().join("scaricati.json")),
            viewing: None,
            watch,
            viewer_since: std::time::Instant::now(),
            link_timer: slint::Timer::default(),
            link_expires: 0,
            link_address: String::new(),
            photos: HashMap::new(),
            staged: HashMap::new(),
            next_staged: 1,
            attach_model,
            previews: HashMap::new(),
            link_model,
            drop_timer: slint::Timer::default(),
            drag_chat: None,
            calls: Default::default(),
            call_ids: HashMap::new(),
            widget_order,
            widget_heights: vec![],
            widget_timer: slint::Timer::default(),
            file_search: FileSearch::default(),
            hidden: !visible,
            agents,
        })
    });
    if keep_running {
        crate::tray::start();
    }
    with_ui(|ui| {
        let policy = ui.agents.apply(ui.settings.agenti.clone());
        if policy != ui.settings.agenti {
            ui.settings.agenti = policy;
            ui.save_settings();
        }
        ui.refresh_agent_settings();
        ui.calendar.start(|| {
            with_ui(Ui::calendar_tick);
        });
        // Before `pending`, which tidies up after an installed update.
        if let Some(done) = crate::update::just_installed() {
            ui.toast(&match done.notes.trim() {
                "" => format!("Trillo aggiornato alla versione {}", done.version),
                notes => format!("Trillo {}: {notes}", done.version),
            });
        }
        if let Some(r) = crate::update::pending() {
            ui.update_status(crate::update::Status::Ready(r));
        }
    });
    connect();
    Ok(())
}

/// Closes the main window (the settings window replaces it).
pub fn close() {
    if let Some(ui) = UI.with(|u| u.borrow_mut().take()) {
        if let Some(engine) = &ui.engine {
            let _ = engine.send(Command::Quit);
        }
        let _ = ui.window.hide();
    }
}

/// Sends the window to the taskbar right after start (autostart with the
/// computer). A moment later, because a window that is not on screen yet
/// ignores the request on some desktops.
pub fn minimize() {
    slint::Timer::single_shot(std::time::Duration::from_millis(400), || {
        with_ui(|ui| minimize_now(ui.window.window()));
    });
}

/// Minimizes the window, asking winit directly. Slint's own `minimized`
/// flag only changes when it differs from what Slint last saw, and on
/// Wayland the desktop never tells a window it came back: after the first
/// minimize the flag stays true and setting it again does nothing.
fn minimize_now(window: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    if window
        .with_winit_window(|w| w.set_minimized(true))
        .is_none()
    {
        window.set_minimized(true);
    }
}

/// Brings the window back: from the icon next to the clock, a click on a
/// notification, or Trillo started again while it runs.
pub fn bring_back() {
    with_ui(Ui::bring_back);
}

/// "Esci da Trillo": closes it for good (calls included).
pub fn quit() {
    let _ = slint::quit_event_loop();
}

/// Ends Trillo once nothing is left on screen and it was not asked to stay
/// in the icon next to the clock (the event loop no longer ends by itself
/// when the last window closes; see `main.rs`).
pub fn quit_if_idle() {
    let stays =
        with_ui(|ui| ui.settings.keep_running || ui.window.window().is_visible()).unwrap_or(false);
    if !stays && !crate::call::is_open() && !crate::setup::is_open() {
        let _ = slint::quit_event_loop();
    }
}

pub fn shutdown() {
    with_ui(|ui| {
        ui.agents.set_engine(None);
        if let Some(engine) = ui.engine.take() {
            let _ = engine.send(Command::Quit);
        }
    });
}

fn connect() {
    let Some(start) = with_ui(|ui| {
        ui.window.set_state(0);
        engine::Start {
            data_dir: settings::data_dir(),
            server: ui.settings.server.clone(),
            team_secret: ui.settings.team_secret.clone(),
            name: ui.settings.name.clone(),
            device_name: settings::device_name(),
            agent: Some(ui.agents.hub.clone()),
            backup: ui.settings.backup_folder(),
            chat_key: ui.settings.chat_key(),
        }
    }) else {
        return;
    };
    let tx = engine::spawn(start, |event| {
        let _ = slint::invoke_from_event_loop(move || {
            with_ui(|ui| ui.on_event(event));
        });
    });
    with_ui(|ui| {
        ui.agents.set_engine(Some(tx.clone()));
        ui.engine = Some(tx);
    });
}

fn command(cmd: Command) {
    with_ui(|ui| ui.command(cmd));
}

/// I got in the call of `chat`: the chat is told, so it offers to join
/// while somebody is in it.
pub fn call_joined(chat: &str, joined_ms: i64) {
    tell_call(chat, joined_ms, 0);
}

/// I left the call of `chat`: the chat is told, for the call history.
pub fn call_left(chat: &str, joined_ms: i64, left_ms: i64) {
    tell_call(chat, joined_ms, left_ms);
}

/// What this device received in a call: added to the team's monthly
/// total on the server, which warns before the call server's free plan
/// runs out.
pub fn call_traffic(bytes: u64, seconds: u64) {
    let tell = move |ui: &mut Ui| ui.command(Command::CallTraffic { bytes, seconds });
    let busy = UI.with(|u| u.try_borrow_mut().is_err());
    if busy {
        slint::Timer::single_shot(Duration::ZERO, move || {
            with_ui(tell);
        });
    } else {
        with_ui(tell);
    }
}

/// Left 0: I am in it.
fn tell_call(chat: &str, joined_ms: i64, left_ms: i64) {
    let tell = {
        let chat = chat.to_string();
        move |ui: &mut Ui| {
            let call = if left_ms == 0 {
                ui.call_ids.get(&chat).cloned()
            } else {
                ui.call_ids.remove(&chat)
            };
            ui.command(Command::CallLeft {
                chat,
                joined_ms,
                left_ms,
                call,
            });
        }
    };
    // Called from inside the window's own work (a new call replacing this
    // one): told a moment later.
    let busy = UI.with(|u| u.try_borrow_mut().is_err());
    if busy {
        slint::Timer::single_shot(Duration::ZERO, move || {
            with_ui(tell);
        });
    } else {
        with_ui(tell);
    }
}

/// Called by the voice timer.
pub fn voice_tick() {
    with_ui(|ui| ui.voice.tick(&ui.window));
}

/// Files dragged from a folder or the desktop onto the window. Slint does
/// not pass these on, so they are taken from the window system's events.
/// The same events carry Ctrl + wheel and Ctrl +/−/0 (see `zoom.rs`),
/// taken before a list under the mouse can scroll with them.
fn wire_drop(w: &MainWindow) {
    use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
    // Run after the event, outside Slint's own handling of it.
    fn later(f: impl FnOnce(&mut Ui) + 'static) {
        slint::Timer::single_shot(Duration::ZERO, move || {
            with_ui(f);
        });
    }
    w.window().on_winit_window_event(|window, event| {
        if matches!(event, WindowEvent::Resized(_)) {
            crate::own_corners(window);
            // On Wayland winit passes no dragged files on: Trillo listens
            // for them itself, on the window shown now.
            #[cfg(target_os = "linux")]
            crate::wayland_drop::watch(window, |drag| {
                post(move |ui| match drag {
                    crate::wayland_drop::Drag::Over => ui.drag_over(true),
                    crate::wayland_drop::Drag::Gone => ui.drag_over(false),
                    crate::wayland_drop::Drag::Dropped(paths) => ui.dropped_all(paths),
                });
            });
        }
        match crate::zoom::look(event) {
            crate::zoom::Asked::Step(dir) => {
                later(move |ui| ui.zoom_step(dir, true));
                return EventResult::PreventDefault;
            }
            crate::zoom::Asked::Swallow => return EventResult::PreventDefault,
            crate::zoom::Asked::Again => later(|ui| ui.zoom_again()),
            crate::zoom::Asked::Nothing => {}
        }
        match event {
            WindowEvent::HoveredFile(_) => later(|ui| ui.drag_over(true)),
            WindowEvent::HoveredFileCancelled => later(|ui| ui.drag_over(false)),
            // Trillo's own drag out, back on its window (Windows tells
            // about it once it is over): nothing to attach.
            WindowEvent::DroppedFile(path) if crate::drag_out::is_own(path) => {
                later(|ui| ui.drag_over(false))
            }
            WindowEvent::DroppedFile(path) => {
                let path = path.clone();
                later(move |ui| ui.dropped(path));
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

fn wire(w: &MainWindow) {
    let weak = w.as_weak();
    w.on_minimize_window(move || {
        if let Some(w) = weak.upgrade() {
            minimize_now(w.window());
        }
    });
    wire_calendar(w);
    wire_stickers(w);
    wire_devices(w);
    w.on_show_archive(|on| {
        with_ui(|ui| {
            ui.archive_view = on;
            ui.refresh_chats();
        });
    });
    wire_settings(w);
    agents::wire(w);
    w.on_search(|text| {
        with_ui(|ui| {
            ui.search = text.to_string();
            ui.refresh_chats();
        });
    });
    w.on_open_chat(|id, side| {
        with_ui(|ui| ui.open_chat(id.as_str(), side));
    });
    w.on_swiss_transfer(|| {
        if let Err(e) = crate::stickers::open_url(attach::SWISS_TRANSFER) {
            tracing::warn!("SwissTransfer non aperto: {e}");
            with_ui(|ui| ui.toast("Il browser non si è aperto: vai su swisstransfer.com"));
        }
    });
    w.on_chat_menu(|id, action| {
        with_ui(|ui| ui.chat_menu(id.as_str(), action.as_str()));
    });
    w.on_send(|pane, text| {
        with_ui(|ui| ui.send_text(pane as usize, text.as_str()));
    });
    w.on_attach(|pane| {
        let Some(chat) = with_ui(|ui| ui.pane_chat(pane as usize)).flatten() else {
            return;
        };
        std::thread::spawn(move || {
            if let Some(paths) = rfd::FileDialog::new()
                .set_title("Scegli i file da inviare")
                .pick_files()
            {
                post(move |ui| ui.stage_paths(&chat, paths));
            }
        });
    });
    w.on_paste(|pane| with_ui(|ui| ui.paste(pane as usize)).unwrap_or(false));
    w.on_remove_attachment(|pane, id| {
        with_ui(|ui| ui.remove_attachment(pane as usize, id));
    });
    w.on_composer_edited(|pane, text| {
        with_ui(|ui| ui.composer_edited(pane as usize, text.as_str()));
    });
    w.on_drop_link(|pane| {
        with_ui(|ui| ui.drop_link(pane as usize));
    });
    w.on_open_link(|url| {
        with_ui(|ui| ui.open_link(url.as_str()));
    });
    wire_drop(w);
    w.on_vote(|pane, id, option| {
        with_ui(|ui| ui.vote(pane as usize, id.as_str(), option as u16));
    });
    w.on_file(|pane, id| {
        with_ui(|ui| ui.file_clicked(pane as usize, id.as_str()));
    });
    w.on_file_download(|pane, id| {
        with_ui(|ui| ui.download(pane as usize, id.as_str()));
    });
    w.on_widget_file(|id| {
        with_ui(|ui| {
            let pane = ui.window.get_focused_pane().max(0) as usize;
            ui.file_clicked(pane, id.as_str());
        });
    });
    let f = w.global::<Fil>();
    f.on_start(|| {
        with_ui(|ui| ui.files_start());
    });
    f.on_changed(|| {
        with_ui(|ui| ui.files_render());
    });
    f.on_close(|| {
        with_ui(|ui| ui.window.global::<Fil>().set_open(false));
    });
    f.on_open_file(|id| {
        with_ui(|ui| ui.files_open(id.as_str()));
    });
    f.on_goto(|id| {
        with_ui(|ui| ui.files_goto(id.as_str()));
    });
    w.on_widget_remove(|w| {
        with_ui(|ui| ui.widget_remove(w));
    });
    w.on_widget_add(|w| {
        with_ui(|ui| ui.widget_add(w));
    });
    w.on_widget_drop(|at, dy| {
        with_ui(|ui| ui.widget_drop(at as usize, dy));
    });
    w.on_widget_height(|at, h| {
        let _ = with_ui(|ui| {
            let at = at as usize;
            if ui.widget_heights.len() <= at {
                ui.widget_heights.resize(at + 1, 0.0);
            }
            ui.widget_heights[at] = h;
        });
    });
    w.on_viewer_close(|| {
        with_ui(|ui| {
            if ui.viewer_since.elapsed() < crate::video::SETTLE {
                return;
            }
            ui.viewing = None;
            ui.watch.closed();
            ui.media.closed();
        });
    });
    w.on_viewer_toggle(|| {
        with_ui(|ui| ui.watch.toggle());
    });
    w.on_viewer_seek(|at| {
        with_ui(|ui| ui.watch.seek(at));
    });
    w.on_viewer_skip(|by| {
        with_ui(|ui| ui.watch.skip(by));
    });
    w.on_viewer_mute(|| {
        with_ui(|ui| ui.watch.mute());
    });
    {
        let d = w.global::<Doc>();
        d.on_close(|| {
            with_ui(|ui| ui.docs.closed());
        });
        d.on_open_outside(|| {
            with_ui(|ui| {
                if let Some(file) = ui.docs.file() {
                    let o = ui.opener(opener::Class::of(&file));
                    ui.open_outside(file, o);
                }
            });
        });
        d.on_save(|| {
            with_ui(|ui| {
                if let Some(file) = ui.docs.file() {
                    save_dialog(file);
                }
            });
        });
        d.on_zoom(|step| {
            with_ui(|ui| ui.docs.zoom(step));
        });
        d.on_scrolled(|top, height| {
            with_ui(|ui| ui.docs.scrolled(top, height));
        });
        d.on_resized(|width| {
            with_ui(|ui| ui.docs.resized(width));
        });
        d.on_page_pressed(|page, x, y| {
            with_ui(|ui| ui.docs.page_pressed(page.max(0) as usize, x, y));
        });
        d.on_page_dragged(|page, x, y| {
            with_ui(|ui| ui.docs.page_dragged(page.max(0) as usize, x, y));
        });
        d.on_page_double_clicked(|page, x, y| {
            with_ui(|ui| ui.docs.page_double_clicked(page.max(0) as usize, x, y));
        });
        d.on_table_pressed(|x, y| {
            with_ui(|ui| ui.docs.table_pressed(x, y));
        });
        d.on_table_dragged(|x, y| {
            with_ui(|ui| ui.docs.table_dragged(x, y));
        });
        d.on_select_all(|| {
            with_ui(|ui| ui.docs.select_all());
        });
        d.on_copy(|| {
            with_ui(|ui| {
                let note = match ui.docs.copy() {
                    Copied::Text(text) => {
                        match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
                            Ok(()) => "Testo copiato",
                            Err(_) => "Non sono riuscito a copiare il testo",
                        }
                    }
                    Copied::Nothing => {
                        "Questo documento non ha testo da copiare (forse è una scansione)"
                    }
                    Copied::NotYet => "Sto leggendo le pagine: riprova tra un attimo",
                };
                ui.toast(note);
            });
        });
    }
    w.on_viewer_copy(|| {
        with_ui(|ui| {
            if let Some(file) = ui.viewing.clone() {
                ui.copy_file(file);
            }
        });
    });
    w.on_viewer_save(|| {
        with_ui(|ui| {
            if let Some(file) = ui.viewing.clone() {
                save_dialog(file);
            }
        });
    });
    w.on_react(|pane, id, emoji| {
        with_ui(|ui| {
            if let Some(chat) = ui.pane_chat(pane as usize) {
                ui.command(Command::Send {
                    chat,
                    body: Body::Reaction {
                        target: id.to_string(),
                        emoji: emoji.to_string(),
                    },
                });
            }
        });
    });
    w.on_reply(|pane, id| {
        with_ui(|ui| ui.set_reply(pane as usize, Some(id.as_str())));
    });
    w.on_cancel_reply(|pane| {
        with_ui(|ui| ui.set_reply(pane as usize, None));
    });
    w.on_call(|pane, video| {
        with_ui(|ui| {
            if let Some(chat) = ui.pane_chat(pane as usize) {
                ui.join_call(&chat, video, true);
            }
        });
    });
    w.on_join_call(|pane, id| {
        with_ui(|ui| {
            let video = ui
                .message(pane as usize, id.as_str())
                .is_some_and(|m| matches!(m.content.body, Body::Call { video: true }));
            if let Some(chat) = ui.pane_chat(pane as usize) {
                ui.call_ids.insert(chat.clone(), id.to_string());
                ui.join_call(&chat, video, false);
            }
        });
    });
    w.on_event_action(|pane, id, action| {
        with_ui(|ui| {
            let Some(chat) = ui.pane_chat(pane as usize) else {
                return;
            };
            let answer = match action.as_str() {
                "yes" => Some(trillo_core::content::Rsvp::Yes),
                "maybe" => Some(trillo_core::content::Rsvp::Maybe),
                "no" => Some(trillo_core::content::Rsvp::No),
                _ => None,
            };
            match (action.as_str(), answer) {
                (_, Some(answer)) => ui.command(Command::AnswerEvent {
                    chat,
                    event: id.to_string(),
                    answer,
                }),
                ("join", _) => ui.join_call(&chat, true, false),
                _ => ui.open_event(&chat, id.as_str()),
            }
        });
    });
    w.on_call_chat(|chat, video| {
        with_ui(|ui| ui.join_call(chat.as_str(), video, true));
    });
    let g = w.global::<crate::Calls>();
    g.on_pick(|key| {
        with_ui(|ui| ui.pick_call(key.as_str()));
    });
    g.on_filter(|only_missed| {
        with_ui(|ui| ui.filter_calls(only_missed));
    });
    g.on_call(|chat, video| {
        with_ui(|ui| ui.join_call(chat.as_str(), video, true));
    });
    g.on_open_chat(|chat| {
        with_ui(|ui| {
            ui.window.set_section(0);
            ui.open_chat(chat.as_str(), false);
        });
    });
    g.on_trillo(|chat| {
        with_ui(|ui| ui.send_trillo(chat.as_str()));
    });
    w.on_call_person(|user, video| {
        with_ui(|ui| {
            ui.pending_direct_call = Some((user.to_string(), video));
            ui.command(Command::OpenDirect(user.to_string()));
        });
    });
    w.on_send_trillo(|pane| {
        with_ui(|ui| {
            if let Some(chat) = ui.pane_chat(pane as usize) {
                ui.send_trillo(&chat);
            }
        });
    });
    w.on_close_pane(|pane| {
        with_ui(|ui| ui.close_pane(pane as usize));
    });
    w.on_toggle_colleague(|id| {
        with_ui(|ui| {
            if !ui.selected.remove(id.as_str()) {
                ui.selected.insert(id.to_string());
            }
            ui.refresh_colleagues();
        });
    });
    w.on_start_chat(|title| {
        with_ui(|ui| ui.start_chat(title.trim()));
    });
    w.on_create_poll(|pane, question, options, multiple| {
        with_ui(|ui| {
            let options: Vec<String> = options
                .iter()
                .map(|o| o.trim().to_string())
                .filter(|o| !o.is_empty())
                .collect();
            if let Some(chat) = ui.pane_chat(pane as usize)
                && options.len() >= 2
            {
                ui.command(Command::Send {
                    chat,
                    body: Body::Poll {
                        question: question.trim().to_string(),
                        options,
                        multiple,
                    },
                });
            }
        });
    });
    w.on_set_presence(|p, status| {
        let presence = match p {
            1 => Presence::Available,
            2 => Presence::Busy,
            3 => Presence::DoNotDisturb,
            4 => Presence::Away,
            5 => Presence::Invisible,
            _ => Presence::Automatic,
        };
        command(Command::SetPresence {
            presence,
            status: Some(status.trim().to_string()),
        });
    });
    w.on_choose_photo(|| {
        std::thread::spawn(|| {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Scegli la foto profilo")
                .add_filter("Immagini", &["jpg", "jpeg", "png", "webp"])
                .pick_file()
            {
                let _ =
                    slint::invoke_from_event_loop(move || command(Command::SetPhoto(Some(path))));
            }
        });
    });
    w.on_remove_photo(|| command(Command::SetPhoto(None)));
    w.on_edit_members(|pane| {
        with_ui(|ui| {
            let members = ui
                .pane_chat(pane as usize)
                .and_then(|chat| ui.chats.iter().find(|c| c.id == chat))
                .map(|c| c.members.clone())
                .unwrap_or_default();
            ui.selected = members.into_iter().filter(|m| *m != ui.me).collect();
            ui.refresh_colleagues();
        });
    });
    w.on_cancel_members(|| {
        with_ui(|ui| {
            ui.selected.clear();
            ui.refresh_colleagues();
        });
    });
    w.on_save_members(|pane| {
        with_ui(|ui| {
            let Some(chat) = ui.pane_chat(pane as usize) else {
                return;
            };
            let current: HashSet<String> = ui
                .chats
                .iter()
                .find(|c| c.id == chat)
                .map(|c| c.members.iter().filter(|m| **m != ui.me).cloned().collect())
                .unwrap_or_default();
            let wanted = std::mem::take(&mut ui.selected);
            let add: Vec<String> = wanted.difference(&current).cloned().collect();
            let remove: Vec<String> = current.difference(&wanted).cloned().collect();
            if !add.is_empty() {
                ui.command(Command::AddMembers {
                    chat: chat.clone(),
                    members: add,
                });
            }
            if !remove.is_empty() {
                ui.command(Command::RemoveMembers {
                    chat,
                    members: remove,
                });
            }
            ui.refresh_colleagues();
        });
    });
    w.on_apply_update(|| {
        let Some(ready) = with_ui(|ui| ui.update.clone()).flatten() else {
            return;
        };
        match crate::update::apply(&ready, false) {
            // The installer waits for this window to close.
            Ok(()) => {
                let _ = slint::quit_event_loop();
            }
            Err(e) => {
                with_ui(|ui| ui.toast(&format!("Aggiornamento non avviato: {e}"))).unwrap_or(())
            }
        }
    });
    w.on_open_settings(|| {
        with_ui(|ui| {
            let g = ui.window.global::<Opz>();
            g.set_server(ui.settings.server.clone().into());
            let or_chip = |id: &str| {
                if id.is_empty() {
                    "chip".to_string()
                } else {
                    id.to_string()
                }
            };
            g.set_notification(or_chip(&ui.settings.notification_sound).into());
            g.set_ringtone(or_chip(&ui.settings.ringtone).into());
            g.set_team_secret(ui.settings.team_secret.clone().into());
            g.set_error("".into());
            g.set_keep_running(ui.settings.keep_running);
            g.set_autostart(crate::autostart::is_on());
            ui.refresh_openers();
            ui.window.global::<Opz>().set_open(true);
        });
    });
    w.on_retry(|| {
        with_ui(|ui| {
            if let Some(engine) = ui.engine.take() {
                let _ = engine.send(Command::Quit);
            }
        });
        connect();
    });
    w.on_record(|pane| {
        with_ui(|ui| {
            let Some(chat) = ui.pane_chat(pane as usize) else {
                return;
            };
            if let Some(other) = ui.voice.recording_pane() {
                // One recording at a time: the old one is thrown away.
                let _ = ui.voice.stop_recording(&ui.window, false);
                if other == pane as usize {
                    return;
                }
            }
            if let Err(e) = ui.voice.record(&ui.window, pane as usize, &chat) {
                ui.toast(&format!("Microfono non disponibile: {e}"));
            }
        });
    });
    w.on_stop_record(|_pane, send| {
        with_ui(|ui| match ui.voice.stop_recording(&ui.window, send) {
            Some(r) => ui.command(Command::SendVoice {
                chat: r.chat,
                data: r.data,
                duration_ms: r.duration_ms,
                waveform: r.waveform,
            }),
            None if send => ui.toast("Registrazione troppo breve"),
            None => {}
        });
    });
    w.on_voice(|pane, id| {
        with_ui(|ui| ui.toggle_voice(pane as usize, id.as_str()));
    });
    w.on_voice_seek(|pane, id, fraction| {
        with_ui(|ui| {
            if let Some((_, file, duration)) = ui.voice_of(pane as usize, id.as_str()) {
                ui.voice
                    .seek(&ui.window, id.as_str(), &file.blob, duration, fraction);
            }
        });
    });
    w.on_message_menu(|pane, id, at| {
        with_ui(|ui| ui.message_menu(pane as usize, id.as_str(), at));
    });
    w.on_message_action(|pane, id, action| {
        with_ui(|ui| ui.message_action(pane as usize, id.as_str(), action.as_str()));
    });
    w.on_forward_to(|pane, id, chat| {
        with_ui(|ui| ui.forward(pane as usize, id.as_str(), chat.as_str()));
    });
    w.on_dark_changed(|dark| {
        with_ui(|ui| {
            ui.settings.dark = dark;
            ui.save_settings();
        });
    });
}

/// The settings page (ui/settings.slint).
fn wire_settings(w: &MainWindow) {
    let g = w.global::<Opz>();
    g.set_version(crate::update::CURRENT.into());
    g.set_update_text("Il primo controllo parte poco dopo l'avvio.".into());
    g.on_save_name(|name| {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        with_ui(|ui| {
            ui.settings.name = name.clone();
            ui.save_settings();
            ui.command(Command::SetName(name));
        });
    });
    g.on_zoom_step(|dir| {
        with_ui(|ui| ui.zoom_step(dir, false));
    });
    g.on_archived_row_changed(|on| {
        with_ui(|ui| {
            ui.settings.archived_row = on;
            if !on {
                ui.archive_view = false;
            }
            ui.save_settings();
            ui.refresh_chats();
        });
    });
    g.on_keep_running_changed(|on| {
        with_ui(|ui| {
            ui.settings.keep_running = on;
            ui.save_settings();
        });
        if on {
            crate::tray::start();
        } else {
            crate::tray::stop();
        }
    });
    g.on_autostart_changed(|on| {
        if let Err(e) = crate::autostart::set(on) {
            with_ui(|ui| {
                ui.window
                    .global::<Opz>()
                    .set_autostart(crate::autostart::is_on());
                ui.toast(&format!("Avvio con il computer non cambiato: {e}"));
            });
        }
    });
    g.on_check_update(crate::update::check_now);
    let choices = |list: &[trillo_media::tones::Tone]| {
        let rows: Vec<SoundChoice> = list
            .iter()
            .enumerate()
            .map(|(i, t)| SoundChoice {
                id: t.id.into(),
                name: t.name.into(),
                desc: if i == 0 {
                    "Quello di sempre".into()
                } else {
                    "".into()
                },
            })
            .collect();
        ModelRc::new(VecModel::from(rows))
    };
    g.set_notifications(choices(&trillo_media::tones::NOTIFICATIONS));
    g.set_ringtones(choices(&trillo_media::tones::RINGTONES));
    g.on_pick_backup(|| {
        let start = with_ui(|ui| ui.settings.backup_folder()).flatten();
        let dialog = rfd::FileDialog::new().set_title("Cartella del backup dei file");
        let dialog = match start.or_else(dirs::home_dir) {
            Some(dir) => dialog.set_directory(dir),
            None => dialog,
        };
        if let Some(folder) = dialog.pick_folder() {
            with_ui(|ui| ui.set_backup(Some(folder)));
        }
    });
    g.on_stop_backup(|| {
        with_ui(|ui| ui.set_backup(None));
    });
    g.on_set_chat_password(|password| {
        with_ui(|ui| ui.set_chat_password(password.as_str()));
    });
    g.on_restore_chats(|| {
        let start = with_ui(|ui| ui.settings.backup_folder()).flatten();
        let dialog = rfd::FileDialog::new()
            .set_title("Backup delle chat da ripristinare")
            .add_filter("Backup delle chat di Trillo", &["backup"]);
        let dialog = match start.or_else(dirs::home_dir) {
            Some(dir) => dialog.set_directory(dir),
            None => dialog,
        };
        if let Some(path) = dialog.pick_file() {
            with_ui(|ui| ui.command(Command::RestoreChats(path)));
        }
    });
    g.on_pick_opener(|id, how| {
        let Some(class) = opener::Class::from_id(&id) else {
            return;
        };
        let chosen = match how.as_str() {
            "trillo" => Some(opener::Opener::Trillo),
            "sistema" => Some(opener::Opener::System),
            _ => pick_program().map(opener::Opener::Program),
        };
        with_ui(|ui| {
            if let Some(chosen) = chosen {
                *ui.opener_slot(class) = chosen.saved();
                ui.save_settings();
            }
            ui.refresh_openers();
        });
    });
    g.on_listen_notification(|id| {
        with_ui(|ui| ui.voice.effect(trillo_media::tones::notification(&id))).unwrap_or(());
    });
    // One ring is enough to hear it.
    g.on_listen_ringtone(|id| {
        with_ui(|ui| ui.voice.effect(trillo_media::tones::ring(&id))).unwrap_or(());
    });
    g.on_pick_notification(|id| {
        with_ui(|ui| {
            ui.voice.effect(trillo_media::tones::notification(&id));
            ui.settings.notification_sound = id.to_string();
            ui.save_settings();
        })
        .unwrap_or(());
    });
    g.on_pick_ringtone(|id| {
        with_ui(|ui| {
            ui.voice.effect(trillo_media::tones::ring(&id));
            ui.settings.ringtone = id.to_string();
            ui.save_settings();
        })
        .unwrap_or(());
    });
    g.on_open_releases(|| {
        if let Err(e) = stickers::open_url(RELEASES) {
            tracing::warn!("pagina dei rilasci non aperta: {e}");
            with_ui(|ui| ui.toast(&format!("Apri {RELEASES} per scaricare l'installer")))
                .unwrap_or(());
        }
    });
    g.on_surprise(|| {
        if let Err(e) = stickers::open_url(SURPRISE) {
            tracing::warn!("sorpresa non aperta: {e}");
        }
    });
    g.on_save_account(|server, secret| {
        let Some(current) = with_ui(|ui| ui.settings.clone()) else {
            return;
        };
        let new = Settings {
            server: server.to_string(),
            team_secret: secret.to_string(),
            ..current
        }
        .normalized();
        with_ui(|ui| {
            let g = ui.window.global::<Opz>();
            g.set_busy(true);
            g.set_error("".into());
        });
        std::thread::spawn(move || {
            let checked = crate::call::check_server(&new.to_config());
            let _ = slint::invoke_from_event_loop(move || {
                let saved = checked.and_then(|()| {
                    settings::save(&new).map_err(|e| format!("impostazioni non salvate: {e}"))
                });
                match saved {
                    // The engine starts again with what was saved.
                    Ok(()) => {
                        with_ui(|ui| {
                            let g = ui.window.global::<Opz>();
                            g.set_busy(false);
                            g.set_open(false);
                            ui.settings = new;
                            if let Some(engine) = ui.engine.take() {
                                let _ = engine.send(Command::Quit);
                            }
                        });
                        connect();
                    }
                    Err(e) => {
                        with_ui(|ui| {
                            let g = ui.window.global::<Opz>();
                            g.set_busy(false);
                            g.set_error(e.into());
                        });
                    }
                }
            });
        });
    });
}

/// Where every release can be downloaded by hand.
const RELEASES: &str = "https://github.com/DamnedMe/trillo/releases/latest";
/// Where ten clicks in a row on the logo lead.
const SURPRISE: &str = "https://youtu.be/dQw4w9WgXcQ";

fn wire_devices(w: &MainWindow) {
    let g = w.global::<Dev>();
    g.on_shown(|| command(Command::Devices));
    g.on_start(|| {
        with_ui(|ui| {
            let g = ui.window.global::<Dev>();
            g.set_qr_side(1);
            g.set_expires("".into());
            ui.command(Command::LinkStart);
            ui.link_timer
                .start(slint::TimerMode::Repeated, Duration::from_secs(1), || {
                    with_ui(Ui::link_tick);
                });
        });
    });
    g.on_answer(|accept| {
        with_ui(|ui| {
            if !accept {
                ui.link_timer.stop();
            }
            ui.command(Command::LinkAnswer(accept));
        });
    });
    g.on_stop(|| {
        with_ui(|ui| {
            // After the yes the chats still have to go over.
            if ui.window.global::<Dev>().get_step() != 3 {
                ui.link_timer.stop();
            }
            ui.link_address.clear();
            ui.command(Command::LinkStop);
        });
    });
    g.on_remove(|device| command(Command::RemoveDevice(device.to_string())));
    g.on_copy_link(|| {
        with_ui(|ui| {
            let copied =
                arboard::Clipboard::new().and_then(|mut c| c.set_text(ui.link_address.clone()));
            match copied {
                Ok(()) => ui.toast("Link copiato: aprilo dal browser del telefono"),
                Err(e) => ui.toast(&format!("Appunti non disponibili: {e}")),
            }
        });
    });
}

fn wire_stickers(w: &MainWindow) {
    let g = w.global::<Stk>();
    g.on_show(|| {
        with_ui(|ui| ui.stickers.show());
    });
    g.on_send(|pane, id| {
        with_ui(|ui| ui.send_sticker(pane, id.as_str()));
    });
    g.on_remove(|id| {
        with_ui(|ui| ui.stickers.remove(id.as_str()));
    });
    g.on_setup_shown(|| {
        with_ui(|ui| {
            // The models of a saved key are listed the first time (free).
            if !ui.settings.gemini_key.is_empty() && !ui.stickers.models_listed() {
                ui.check_sticker_key(None);
            }
        });
    });
    g.on_open_page(|page| {
        if let Err(address) = stickers::open_page(page) {
            with_ui(|ui| {
                ui.toast(&format!(
                    "Non riesco ad aprire il browser: vai su {address}"
                ))
            });
        }
    });
    g.on_check_key(|key| {
        with_ui(|ui| ui.check_sticker_key(Some(key.trim().to_string())));
    });
    g.on_remove_key(|| {
        with_ui(|ui| {
            ui.settings.gemini_key.clear();
            ui.settings.sticker_model.clear();
            ui.save_settings();
            ui.stickers.key_removed(&ui.window);
        });
    });
    g.on_choose_model(|index| {
        with_ui(|ui| {
            if let Some(model) = ui.stickers.choose_model(&ui.window, index) {
                ui.settings.sticker_model = model;
                ui.save_settings();
            }
        });
    });
    g.on_generate(|subject, style| {
        with_ui(|ui| ui.draw_sticker(subject.trim(), style.max(0) as usize));
    });
    g.on_keep(|send| {
        with_ui(|ui| ui.keep_made_sticker(send));
    });
    g.on_discard(|| {
        with_ui(|ui| ui.stickers.forget_made(&ui.window));
    });
}

fn wire_calendar(w: &MainWindow) {
    let g = w.global::<Cal>();
    g.on_move(|dir| {
        with_ui(|ui| ui.with_cal(|c, w, ctx| c.step(w, ctx, dir)));
    });
    g.on_set_view(|view| {
        with_ui(|ui| ui.with_cal(|c, w, ctx| c.set_view(w, ctx, view)));
    });
    g.on_show_day(|cell| {
        with_ui(|ui| ui.with_cal(|c, w, ctx| c.show_day(w, ctx, cell.max(0) as usize)));
    });
    g.on_open_event(|chat, id| {
        with_ui(|ui| ui.open_event(chat.as_str(), id.as_str()));
    });
    g.on_new_at(|column, hour| {
        with_ui(|ui| {
            ui.with_cal(|c, w, ctx| {
                let day = c.day_of(column.max(0) as usize);
                let minutes = (hour.max(0.0) * 60.0) as u32;
                c.open_plan(w, ctx, Some(day), Some(minutes), None);
            })
        });
    });
    g.on_new_on(|cell| {
        with_ui(|ui| {
            ui.with_cal(|c, w, ctx| {
                let day = c.day_of(cell.max(0) as usize);
                c.open_plan(w, ctx, Some(day), None, None);
            })
        });
    });
    g.on_plan(|| {
        with_ui(|ui| ui.with_cal(|c, w, ctx| c.open_plan(w, ctx, None, None, None)));
    });
    g.on_answer(|chat, id, answer| {
        with_ui(|ui| {
            if let Some(answer) = calendar::answer_of_code(answer) {
                ui.command(Command::AnswerEvent {
                    chat: chat.to_string(),
                    event: id.to_string(),
                    answer,
                });
            }
        });
    });
    g.on_join(|chat| {
        with_ui(|ui| {
            ui.calendar.close_detail(&ui.window);
            ui.join_call(chat.as_str(), true, false);
        });
    });
    g.on_edit_event(|| {
        with_ui(|ui| ui.with_cal(|c, w, ctx| c.edit_detail(w, ctx)));
    });
    g.on_cancel_event(|| {
        with_ui(|ui| {
            if let Some((chat, event)) = ui.calendar.detail() {
                ui.command(Command::CancelEvent { chat, event });
            }
            ui.calendar.close_detail(&ui.window);
        });
    });
    g.on_open_chat(|chat| {
        with_ui(|ui| {
            ui.calendar.close_detail(&ui.window);
            ui.window.set_section(0);
            ui.open_chat(chat.as_str(), false);
        });
    });
    g.on_plan_pick_day(|day| {
        with_ui(|ui| ui.with_cal(|c, w, ctx| c.pick_day(w, ctx, day.max(0) as usize)));
    });
    g.on_plan_pick_slot(|slot| {
        with_ui(|ui| ui.with_cal(|c, w, ctx| c.pick_slot(w, ctx, slot.max(0) as usize)));
    });
    g.on_plan_changed(|| {
        with_ui(|ui| ui.with_cal(|c, w, ctx| c.refresh_plan(w, ctx)));
    });
    g.on_plan_save(|| {
        with_ui(|ui| {
            let Some((chat, editing, info)) = ui.calendar.planned(&ui.window) else {
                ui.toast("Scegli un titolo e un orario");
                return;
            };
            ui.command(match editing {
                Some(event) => Command::MoveEvent { chat, event, info },
                None => Command::PlanEvent { chat, info },
            });
            ui.calendar.close_plan(&ui.window);
        });
    });
}

impl Ui {
    /// Runs `f` on the calendar with what it needs, then asks the engine
    /// for more days if the calendar now shows days it does not have.
    fn with_cal<R>(&mut self, f: impl FnOnce(&mut Calendar, &MainWindow, &Ctx) -> R) -> R {
        let ctx = Ctx {
            me: &self.me,
            users: &self.users,
            chats: &self.chats,
        };
        let out = f(&mut self.calendar, &self.window, &ctx);
        if let Some((from_ms, to_ms)) = self.calendar.wanted_range() {
            self.command(Command::Calendar { from_ms, to_ms });
        }
        out
    }

    /// Opens the card of an event (from the calendar or a chat bubble).
    fn open_event(&mut self, chat: &str, id: &str) {
        if id.starts_with(calendar::CALL_PREFIX) {
            self.show_call(chat);
            return;
        }
        let copy = self
            .panes
            .iter()
            .filter(|p| p.chat == chat)
            .flat_map(|p| p.raw.iter())
            .find(|m| m.content.id == id)
            .and_then(|m| m.event.clone());
        self.with_cal(|c, w, ctx| c.open_detail(w, ctx, chat, id, copy));
    }

    /// Every 20 seconds: reminders with a notification and the trillo sound.
    fn calendar_tick(&mut self) {
        self.refresh_call_rows();
        if self.trilli_day != Local::now().date_naive() {
            self.trilli_day = Local::now().date_naive();
            for i in 0..self.panes.len() {
                self.fill_trilli(i);
            }
        }
        let due = self.with_cal(|c, w, ctx| c.tick(w, ctx));
        let quiet = self
            .users
            .get(&self.me)
            .is_some_and(|u| u.presence == Presence::DoNotDisturb);
        for (title, body, chat, id) in due {
            if !quiet {
                self.voice.effect(trillo_media::tones::notification(
                    &self.settings.notification_sound,
                ));
                self.window.invoke_shake();
            }
            self.toast(&title);
            notify::show(title, body, move || {
                with_ui(|ui| {
                    ui.bring_back();
                    ui.window.set_section(2);
                    ui.open_event(&chat, &id);
                });
            });
        }
    }

    fn command(&self, cmd: Command) {
        if let Some(engine) = &self.engine {
            let _ = engine.send(cmd);
        }
    }

    /// Once a second while a phone is being linked.
    fn link_tick(&mut self) {
        let g = self.window.global::<Dev>();
        if g.get_step() == 1 {
            g.set_expires(devices::time_left(self.link_expires, engine::now_ms()).into());
        }
        self.command(Command::LinkTick);
    }

    fn link_step(&mut self, step: LinkStep) {
        let g = self.window.global::<Dev>();
        match step {
            LinkStep::Code {
                address,
                expires_at,
            } => {
                self.link_expires = expires_at;
                self.link_address = address.clone();
                match devices::qr(&address) {
                    Some((picture, side)) => {
                        g.set_qr(picture);
                        g.set_qr_side(side);
                        g.set_expires(devices::time_left(expires_at, engine::now_ms()).into());
                        g.set_step(1);
                    }
                    None => {
                        self.link_timer.stop();
                        self.command(Command::LinkStop);
                        g.set_message("Non riesco a disegnare il codice.".into());
                        g.set_step(5);
                    }
                }
            }
            LinkStep::Asked { code, device_name } => {
                // Read: the code is spent.
                self.link_address.clear();
                g.set_code(code.into());
                g.set_phone_name(device_name.into());
                // Let in without asking: straight to the chats going over.
                g.set_step(3);
            }
            LinkStep::Sending => g.set_step(3),
            LinkStep::Done {
                device,
                device_name,
                chats,
                messages,
            } => {
                self.link_timer.stop();
                g.set_phone_id(device.into());
                g.set_phone_name(device_name.into());
                g.set_summary(devices::summary(chats, messages).into());
                g.set_step(4);
                if !g.get_open() {
                    self.toast("Telefono collegato");
                }
            }
            LinkStep::Ended(why) => {
                self.link_timer.stop();
                g.set_message(why.into());
                // Only where the person is following the link.
                if g.get_step() != 0 {
                    g.set_step(5);
                }
            }
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Ready { me } => {
                self.me = me;
                self.window.set_state(1);
                self.refresh_me();
                self.with_cal(|c, w, ctx| c.refresh(w, ctx));
            }
            Event::Failed(e) => {
                self.window.set_state(2);
                self.window.set_failure(e.into());
                self.engine = None;
            }
            Event::Online(on) => self.window.set_online(on),
            Event::Users(users) => {
                self.users = users.into_iter().map(|u| (u.id.clone(), u)).collect();
                self.load_photos();
                self.refresh_me();
                self.refresh_colleagues();
                self.refresh_chats();
                self.refresh_pane_headers();
                self.refresh_calls();
                self.refresh_calendar_calls();
            }
            Event::Calls(records) => self.set_calls(records),
            Event::Chats(chats) => {
                self.chats = chats;
                if self.window.global::<Opz>().get_open() {
                    self.refresh_agent_settings();
                }
                self.refresh_calls();
                self.drop_missing_panes();
                self.refresh_trillo();
                self.refresh_chats();
                self.refresh_pane_headers();
                // Chats on screen are read as soon as something arrives
                // (not while the window is closed: nobody sees them).
                if !self.hidden {
                    self.read_shown();
                }
            }
            Event::Messages {
                chat,
                messages,
                read_by_last,
            } => self.set_messages(&chat, messages, read_by_last),
            Event::Files { chat, messages } => self.files_loaded(&chat, messages),
            Event::Trillo { chat, from } => {
                let my_presence = self.users.get(&self.me).map(|u| u.presence);
                if my_presence.is_none_or(|p| p.accepts_trillo()) {
                    self.window.invoke_shake();
                    self.voice.effect(trillo_media::tones::notification(
                        &self.settings.notification_sound,
                    ));
                }
                let name = self.name_of(&from);
                let title = self
                    .chats
                    .iter()
                    .find(|c| c.id == chat)
                    .filter(|c| c.kind != ChatKind::Direct)
                    .map(|c| format!(" in {}", c.title))
                    .unwrap_or_default();
                let text = format!("{name} ti ha mandato un trillo{title}");
                self.toast(&text);
                if self.should_notify(&chat, true) {
                    self.notify("Trillo!".into(), text, &chat);
                }
            }
            Event::Incoming {
                chat,
                from,
                preview,
                call,
            } => {
                let name = self.name_of(&from);
                let group = self
                    .chats
                    .iter()
                    .find(|c| c.id == chat)
                    .filter(|c| c.kind != ChatKind::Direct)
                    .map(|c| c.title.clone());
                if let Some(video) = call {
                    // A call rings like a trillo, unless I asked for quiet.
                    let what = if video {
                        "una videochiamata"
                    } else {
                        "una chiamata"
                    };
                    let text = match &group {
                        Some(g) => format!("{name} ha avviato {what} in {g}"),
                        None => format!("{name} ti sta chiamando"),
                    };
                    let quiet = self
                        .users
                        .get(&self.me)
                        .is_some_and(|u| u.presence == Presence::DoNotDisturb);
                    if !quiet {
                        self.voice
                            .effect(trillo_media::tones::ringing(&self.settings.ringtone));
                        self.toast(&text);
                    }
                    if self.should_notify(&chat, true) {
                        self.notify("Chiamata".into(), text, &chat);
                    }
                } else if self.should_notify(&chat, false) {
                    let (title, body) = match group {
                        Some(g) => (g, format!("{name}: {preview}")),
                        None => (name, preview),
                    };
                    self.notify(title, body, &chat);
                }
            }
            Event::Open(chat) => {
                self.open_chat(&chat, false);
                // A call to a colleague from the Calls tab: their direct chat
                // is ready now.
                let direct = self.chats.iter().find(|c| c.id == chat).cloned();
                if let Some((user, video)) = self.pending_direct_call.take()
                    && direct.is_none_or(|c| c.members.contains(&user))
                {
                    self.window.set_section(0);
                    self.join_call(&chat, video, true);
                }
            }
            Event::CallReady {
                chat,
                video,
                ticket,
                call,
            } => {
                if let Some(call) = call {
                    self.call_ids.insert(chat.clone(), call);
                }
                if self.pending_call.as_deref() == Some(chat.as_str()) {
                    self.pending_call = None;
                    self.start_call(&chat, ticket, video);
                }
            }
            Event::Voice { blob, data } => {
                if let Err(e) = self.voice.loaded(&self.window, &blob, &data) {
                    self.toast(&format!("Messaggio vocale non riproducibile: {e}"));
                }
            }
            Event::StickerSent { sticker, file } => self.stickers.sent(&sticker, file),
            Event::Sticker { blob, png } => self.stickers.downloaded(&blob, png),
            Event::ChatPhoto { blob, bytes } => self.media.downloaded(&blob, bytes),
            Event::Document { blob, bytes } => self.docs.downloaded(&blob, bytes),
            Event::Video { blob, path } => {
                if let Some(note) = self.watch.ready(&blob, path) {
                    self.viewing = None;
                    self.toast(&note);
                }
            }
            Event::Downloaded { blob, saved } => self.downloaded(&blob, saved),
            Event::Photo { avatar, pixels } => {
                self.photos.insert(avatar, pixels.map(Image::from_rgba8));
                self.refresh_me();
                self.refresh_colleagues();
                self.refresh_chats();
                self.refresh_pane_headers();
                self.refresh_pane_messages();
                self.refresh_calls();
            }
            Event::Calendar { events, upcoming } => {
                self.with_cal(|c, w, ctx| c.set_events(w, ctx, events, upcoming));
            }
            Event::Devices(list) => {
                let g = self.window.global::<Dev>();
                g.set_devices(ModelRc::new(VecModel::from(devices::rows(list))));
                g.set_loaded(true);
            }
            Event::Link(step) => self.link_step(step),
            Event::Error(e) => self.toast(&e),
            Event::Notice(n) => self.toast(&n),
            Event::ChatBackup(day) => {
                self.settings.chat_backup_at = day;
                self.save_settings();
                self.refresh_backup();
            }
            Event::UpdateStatus(status) => self.update_status(status),
        }
    }

    /// A desktop notification is due when Trillo is in the background (or,
    /// if that cannot be known, when the chat is not on screen), the chat is
    /// not muted and I am not on "do not disturb".
    fn should_notify(&self, chat: &str, trillo: bool) -> bool {
        let muted = self.chats.iter().any(|c| c.id == chat && c.muted);
        let my_presence = self.users.get(&self.me).map(|u| u.presence);
        if (muted && !trillo) || my_presence == Some(Presence::DoNotDisturb) {
            return false;
        }
        let on_screen = self.panes.iter().any(|p| p.chat == chat);
        match notify::window_active(&self.window) {
            Some(active) => !active,
            None => !on_screen,
        }
    }

    fn notify(&self, title: String, body: String, chat: &str) {
        let chat = chat.to_string();
        notify::show(title, body, move || {
            with_ui(|ui| {
                ui.bring_back();
                ui.open_chat(&chat, false);
            });
        });
    }

    /// Shows where automatic updates stand on the settings page; a
    /// downloaded release also gets the button in the header.
    fn update_status(&mut self, status: crate::update::Status) {
        use crate::update::Status;
        let g = self.window.global::<Opz>();
        let (state, text) = match status {
            Status::Off(why) => (6, why),
            Status::Checking => (1, "Verifico sul server del team…".to_string()),
            Status::UpToDate(at) => (2, format!("Hai l'ultima versione · verificato alle {at}")),
            Status::Downloading(version) => (3, format!("Trovata la {version}, la scarico…")),
            Status::Failed(at, why) => (5, format!("Verifica delle {at} non riuscita: {why}")),
            Status::Ready(ready) => {
                let text = format!("La {} è pronta.", ready.version);
                self.window.set_update_version(ready.version.clone().into());
                self.update = Some(ready);
                (4, text)
            }
        };
        g.set_update_state(state);
        g.set_update_text(text.into());
    }

    /// One step of the window's size (see `zoom.rs`): applied, saved, and
    /// shown for a moment in a pill at the top when it came from the
    /// keyboard or the wheel (the settings page shows it already).
    /// Over an open PDF the step goes to the PDF's own zoom instead.
    fn zoom_step(&mut self, dir: i32, pill: bool) {
        // Over an open PDF, Ctrl + wheel enlarges the pages, as in a reader.
        let d = self.window.global::<Doc>();
        if pill && d.get_open() && d.get_kind() == 0 {
            self.docs.zoom(dir);
            return;
        }
        let g = self.window.global::<Opz>();
        // From the size on screen, which can be less than the one chosen
        // when the window is small.
        let pct = crate::zoom::next(g.get_zoom(), dir);
        let used = crate::zoom::apply(self.window.window(), pct);
        g.set_zoom(used);
        // Larger than the window holds: the size stays, and the pill says why.
        g.set_zoom_full(used < pct);
        if pill {
            g.set_zoom_pill(true);
            let w = self.window.as_weak();
            self.zoom_timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(2200),
                move || {
                    if let Some(w) = w.upgrade() {
                        w.global::<Opz>().set_zoom_pill(false);
                        w.global::<Opz>().set_zoom_full(false);
                    }
                },
            );
        }
        if used != self.settings.zoom {
            self.settings.zoom = used;
            self.save_settings();
        }
    }

    /// The window was resized or moved to a screen with another scale: the
    /// chosen size again, as much of it as the window holds now.
    fn zoom_again(&mut self) {
        let used = crate::zoom::apply(self.window.window(), self.settings.zoom);
        self.window.global::<Opz>().set_zoom(used);
    }

    /// Every few milliseconds while a video is open.
    fn video_tick(&mut self) {
        if let Some(note) = self.watch.tick() {
            self.viewing = None;
            self.toast(&note);
        }
    }

    fn toast(&mut self, text: &str) {
        self.window.set_toast(text.into());
        let w = self.window.as_weak();
        self.toast_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_secs(4),
            move || {
                if let Some(w) = w.upgrade() {
                    w.set_toast(SharedString::new());
                }
            },
        );
    }

    fn name_of(&self, id: &str) -> String {
        self.users
            .get(id)
            .map(|u| u.name.clone())
            .unwrap_or_else(|| "Un collega".into())
    }

    /// Asks for the photos not seen yet.
    fn load_photos(&mut self) {
        let wanted: Vec<String> = self
            .users
            .values()
            .filter_map(|u| u.avatar.clone())
            .filter(|a| !self.photos.contains_key(a))
            .collect();
        for avatar in wanted {
            self.photos.insert(avatar.clone(), None);
            self.command(Command::LoadPhoto(avatar));
        }
    }

    /// The photo of a colleague, or an empty picture (the initials show).
    fn photo(&self, user: &str) -> Image {
        self.users
            .get(user)
            .and_then(|u| u.avatar.as_ref())
            .and_then(|a| self.photos.get(a).cloned().flatten())
            .unwrap_or_default()
    }

    fn refresh_me(&self) {
        self.window.set_me_photo(self.photo(&self.me));
        if let Some(me) = self.users.get(&self.me) {
            self.window.set_me_name(me.name.clone().into());
            self.window.set_me_initials(initials(&me.name).into());
            self.window.set_me_hue(hue(&me.id));
            self.window.set_me_presence(presence_dot(me.presence));
            self.window.set_me_status(me.status.clone().into());
        }
    }

    fn refresh_colleagues(&self) {
        let mut list: Vec<&User> = self.users.values().filter(|u| u.id != self.me).collect();
        list.sort_by_key(|u| u.name.to_lowercase());
        let rows: Vec<Colleague> = list
            .into_iter()
            .map(|u| Colleague {
                id: u.id.clone().into(),
                name: u.name.clone().into(),
                initials: initials(&u.name).into(),
                hue: hue(&u.id),
                photo: self.photo(&u.id),
                presence: presence_dot(u.presence),
                status: u.status.clone().into(),
                selected: self.selected.contains(&u.id),
            })
            .collect();
        self.colleague_model.set_vec(rows);
        self.refresh_team_now();
    }

    fn refresh_chats(&self) {
        let needle = self.search.trim().to_lowercase();
        let open: HashSet<&str> = self.panes.iter().map(|p| p.chat.as_str()).collect();
        // A search looks everywhere, archived chats included.
        let archive_view = self.archive_view && needle.is_empty();
        let rows: Vec<ChatItem> = self
            .chats
            .iter()
            .filter(|c| {
                if needle.is_empty() {
                    c.archived == archive_view
                } else {
                    c.title.to_lowercase().contains(&needle)
                }
            })
            .map(|c| self.chat_item(c, open.contains(c.id.as_str())))
            .collect();
        sync_model(&self.chat_model, rows);
        let archived = if needle.is_empty() {
            self.chats.iter().filter(|c| c.archived).count()
        } else {
            0
        };
        self.window.set_archived_count(archived as i32);
        self.window.set_archive_view(archive_view);
        let unread: u32 = self
            .chats
            .iter()
            .filter(|c| !c.muted)
            .map(|c| c.unread)
            .sum();
        self.window.set_unread_total(unread as i32);
        crate::tray::set_unread(
            self.chats
                .iter()
                .filter(|c| !c.hidden && !c.gone && ((!c.muted && c.unread > 0) || c.trillo))
                .count(),
        );
        self.window
            .set_trillo_waiting(self.chats.iter().any(|c| c.trillo));
        let team = self
            .chats
            .iter()
            .find(|c| c.kind == ChatKind::Team && c.active)
            .map(|c| c.id.clone())
            .unwrap_or_default();
        self.window.set_team_chat(team.into());
    }

    fn other_member(&self, c: &ChatSummary) -> Option<&User> {
        c.members
            .iter()
            .find(|m| **m != self.me)
            .and_then(|m| self.users.get(m))
    }

    fn chat_item(&self, c: &ChatSummary, open: bool) -> ChatItem {
        let group = c.kind != ChatKind::Direct;
        let (hue_id, presence, photo) = match (group, self.other_member(c)) {
            (false, Some(u)) => (u.id.clone(), presence_dot(u.presence), self.photo(&u.id)),
            _ => (c.id.clone(), -1, Image::default()),
        };
        ChatItem {
            id: c.id.clone().into(),
            title: c.title.clone().into(),
            initials: initials(&c.title).into(),
            hue: hue(&hue_id),
            photo,
            preview: c.last_preview.clone().into(),
            time: short_time(c.last_at).into(),
            unread: c.unread as i32,
            trillo: c.trillo,
            presence,
            group,
            pinned: c.pinned,
            muted: c.muted,
            active: c.active,
            open,
            archived: c.archived,
            kind: match c.kind {
                ChatKind::Direct => 0,
                ChatKind::Group => 1,
                ChatKind::Team => 2,
            },
            can_delete_all: c.kind == ChatKind::Group
                && c.active
                && c.owner.as_deref() == Some(self.me.as_str()),
            gone: c.gone,
        }
    }

    fn pane_header(
        &self,
        chat: &str,
        messages: ModelRc<MessageItem>,
        trilli: ModelRc<TrilloEntry>,
    ) -> PaneData {
        let Some(c) = self.chats.iter().find(|c| c.id == chat) else {
            return PaneData {
                chat_id: chat.into(),
                title: "Chat".into(),
                messages,
                trilli,
                active: true,
                ..Default::default()
            };
        };
        let group = c.kind != ChatKind::Direct;
        let other = self.other_member(c);
        let subtitle = if group {
            let online = c
                .members
                .iter()
                .filter_map(|m| self.users.get(m))
                .filter(|u| u.id != self.me && presence_dot(u.presence) == 1)
                .count();
            format!(
                "{} membri · {} online · cifrato end-to-end",
                c.members.len(),
                online
            )
        } else {
            match other {
                Some(u) if !u.status.is_empty() => format!("{} · cifrato end-to-end", u.status),
                Some(u) => format!("{} · cifrato end-to-end", presence_label(u.presence)),
                None => "cifrato end-to-end".into(),
            }
        };
        PaneData {
            chat_id: c.id.clone().into(),
            title: c.title.clone().into(),
            subtitle: subtitle.into(),
            initials: initials(&c.title).into(),
            hue: hue(other
                .filter(|_| !group)
                .map(|u| u.id.as_str())
                .unwrap_or(&c.id)),
            photo: other
                .filter(|_| !group)
                .map(|u| self.photo(&u.id))
                .unwrap_or_default(),
            presence: other.map(|u| presence_dot(u.presence)).unwrap_or(-1),
            presence_label: other
                .filter(|_| !group)
                .map(|u| capitalized(presence_label(u.presence)))
                .unwrap_or_default()
                .into(),
            status: other
                .filter(|_| !group)
                .map(|u| u.status.clone())
                .unwrap_or_default()
                .into(),
            group,
            team: c.kind == ChatKind::Team,
            active: c.active,
            messages,
            trilli,
            trillo_to: other
                .filter(|_| !group)
                .map(|u| first_name(&u.name))
                .unwrap_or_default()
                .into(),
        }
    }

    fn refresh_pane_headers(&self) {
        for (i, p) in self.panes.iter().enumerate() {
            let data = self.pane_header(
                &p.chat,
                ModelRc::from(p.model.clone()),
                ModelRc::from(p.trilli.clone()),
            );
            if self.pane_model.row_data(i).as_ref() != Some(&data) {
                self.pane_model.set_row_data(i, data);
            }
        }
    }

    fn refresh_replies(&mut self) {
        let texts: Vec<SharedString> = self
            .panes
            .iter()
            .map(|p| {
                p.reply
                    .as_ref()
                    .map(|r| r.1.clone())
                    .unwrap_or_default()
                    .into()
            })
            .collect();
        self.reply_model.set_vec(texts);
        self.editing_model
            .set_vec(self.panes.iter().map(|p| p.editing).collect::<Vec<_>>());
        self.refresh_trillo();
        self.refresh_attachments();
        self.refresh_links();
        self.refresh_agent_cards();
    }

    // ---- link previews --------------------------------------------------------

    /// The text of a composer changed: its first link gets a preview,
    /// read from here in the background.
    fn composer_edited(&mut self, pane: usize, text: &str) {
        let Some(p) = self.panes.get_mut(pane) else {
            return;
        };
        let url = if p.editing { None } else { links::first(text) };
        if p.link.as_ref().map(|l| &l.0) == url.as_ref() {
            return;
        }
        p.link = url.clone().map(|u| (u, false));
        if let Some(url) = url
            && !self.previews.contains_key(&url)
        {
            // Read only once the writing has paused: typing an address
            // letter by letter must not ask every site along the way.
            slint::Timer::single_shot(std::time::Duration::from_millis(700), move || {
                post(move |ui| ui.read_link(url));
            });
        }
        self.refresh_links();
    }

    /// Reads the page of a link still in a field, once.
    fn read_link(&mut self, url: String) {
        let wanted = self
            .panes
            .iter()
            .any(|p| p.link.as_ref().is_some_and(|l| l.0 == url));
        if !wanted || self.previews.contains_key(&url) {
            return;
        }
        self.previews.insert(url.clone(), Preview::Loading);
        std::thread::spawn(move || {
            let fetched = links::fetch(&url);
            // Decoded here: the window thread only wraps the pixels.
            let pixels = fetched
                .as_ref()
                .and_then(|f| f.image.as_deref())
                .and_then(|bytes| image::load_from_memory(bytes).ok())
                .map(|i| {
                    let rgba = i.to_rgba8();
                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        rgba.as_raw(),
                        rgba.width(),
                        rgba.height(),
                    )
                });
            post(move |ui| ui.preview_read(url, fetched, pixels));
        });
        self.refresh_links();
    }

    fn preview_read(
        &mut self,
        url: String,
        fetched: Option<Fetched>,
        pixels: Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
    ) {
        let preview = match fetched {
            Some(f) => Preview::Ready(
                Box::new(f),
                pixels.map(Image::from_rgba8).unwrap_or_default(),
            ),
            None => Preview::Failed,
        };
        self.previews.insert(url, preview);
        self.refresh_links();
    }

    /// The X on the preview: the link leaves without it.
    fn drop_link(&mut self, pane: usize) {
        if let Some((_, dropped)) = self.panes.get_mut(pane).and_then(|p| p.link.as_mut()) {
            *dropped = true;
        }
        self.refresh_links();
    }

    fn refresh_links(&mut self) {
        let rows: Vec<LinkStrip> = self
            .panes
            .iter()
            .map(|p| match &p.link {
                Some((url, false)) => {
                    let site = links::domain(url);
                    let base = LinkStrip {
                        letter: letter_of(&site).into(),
                        hue: hue(&site),
                        site: site.clone().into(),
                        title: url.clone().into(),
                        ..Default::default()
                    };
                    match self.previews.get(url) {
                        // Waiting for the pause in the writing, or reading.
                        None | Some(Preview::Loading) => LinkStrip { state: 1, ..base },
                        Some(Preview::Ready(f, picture)) => LinkStrip {
                            state: 2,
                            title: f.title.clone().into(),
                            site: f.site.clone().into(),
                            has_picture: picture.size().width > 0,
                            picture: picture.clone(),
                            ..base
                        },
                        Some(Preview::Failed) => LinkStrip::default(),
                    }
                }
                _ => LinkStrip::default(),
            })
            .collect();
        self.link_model.set_vec(rows);
    }

    /// What goes with a text sent from `pane`: the preview read while it
    /// was typed, or a request to read it now.
    fn link_job(&mut self, pane: usize, text: &str) -> Option<LinkJob> {
        let (url, dropped) = self.panes.get_mut(pane)?.link.take()?;
        if dropped || links::first(text).as_ref() != Some(&url) {
            return None;
        }
        match self.previews.get(&url) {
            Some(Preview::Ready(f, _)) => Some(LinkJob::Ready((**f).clone())),
            // Sent before the page was read: the engine reads it.
            None | Some(Preview::Loading) => Some(LinkJob::Fetch(url)),
            Some(Preview::Failed) => None,
        }
    }

    fn open_link(&mut self, url: &str) {
        if !links::openable(url) {
            return;
        }
        if let Err(e) = stickers::open_url(url) {
            self.toast(&format!("link non aperto: {e}"));
        }
    }

    // ---- files waiting above the composer ----------------------------------

    /// Puts the waiting files of each chat on screen above its composer.
    fn refresh_attachments(&mut self) {
        let rows: Vec<ModelRc<Attachment>> = self
            .panes
            .iter()
            .map(|p| {
                let items: Vec<Attachment> = self
                    .staged
                    .get(&p.chat)
                    .map(|list| {
                        list.iter()
                            .map(|f| Attachment {
                                id: f.id,
                                name: f.name.clone().into(),
                                detail: attach::detail(&f.name, f.size).into(),
                                photo: f.preview.clone().unwrap_or_default(),
                                picture: attach::is_picture(&f.name),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                ModelRc::from(Rc::new(VecModel::from(items)))
            })
            .collect();
        self.attach_model.set_vec(rows);
    }

    fn stage(&mut self, chat: &str, name: String, size: u64, source: Source) -> i32 {
        let id = self.next_staged;
        self.next_staged += 1;
        self.staged
            .entry(chat.to_string())
            .or_default()
            .push(Staged {
                id,
                name,
                size,
                source,
                preview: None,
            });
        id
    }

    fn set_preview(&mut self, id: i32, pixels: attach::Pixels) {
        if let Some(f) = self.staged.values_mut().flatten().find(|f| f.id == id) {
            f.preview = Some(Image::from_rgba8(pixels));
            self.refresh_attachments();
        }
    }

    /// Files from the paperclip, a drag or Ctrl+V, for `chat`.
    fn stage_paths(&mut self, chat: &str, paths: Vec<std::path::PathBuf>) {
        let scale = self.window.window().scale_factor();
        let mut refused = vec![];
        let mut too_big = None;
        for path in paths {
            let size = match attach::refusal(&path) {
                Ok(size) => size,
                Err(_) if attach::too_big(&path) => {
                    too_big.get_or_insert_with(|| attach::display_name(&path));
                    continue;
                }
                Err(why) => {
                    refused.push(why);
                    continue;
                }
            };
            let name = attach::display_name(&path);
            let picture = attach::is_picture(&name);
            let id = self.stage(chat, name, size, Source::Path(path.clone()));
            if picture && size <= media::LARGEST_SHOWN {
                std::thread::spawn(move || {
                    if let Some(pixels) = attach::preview_of_file(&path, scale) {
                        post(move |ui| ui.set_preview(id, pixels));
                    }
                });
            }
        }
        if let Some(name) = too_big {
            // Offered SwissTransfer instead (see main.slint).
            self.window.set_too_big(name.into());
        }
        if let Some(first) = refused.first() {
            self.toast(&match refused.len() {
                1 => format!("{first}."),
                n => format!("{first} (e altri {} file non allegati).", n - 1),
            });
        }
        self.refresh_attachments();
        self.focus_composer(chat);
    }

    /// Ctrl+V in a composer: files or a picture on the clipboard wait to be
    /// sent; false lets the text field paste text as always.
    fn paste(&mut self, pane: usize) -> bool {
        let Some(chat) = self.pane_chat(pane) else {
            return false;
        };
        match attach::clipboard() {
            Clip::Text => false,
            Clip::Files(paths) => {
                self.stage_paths(&chat, paths);
                true
            }
            Clip::Picture(picture) => {
                let scale = self.window.window().scale_factor();
                std::thread::spawn(move || match attach::png(&picture) {
                    Ok(bytes) => {
                        let pixels =
                            attach::preview(image::DynamicImage::ImageRgba8(picture), scale);
                        post(move |ui| {
                            if bytes.len() as u64 > attach::MAX_SIZE {
                                ui.toast("L'immagine incollata è troppo grande: al massimo 50 MB.");
                                return;
                            }
                            let size = bytes.len() as u64;
                            let id =
                                ui.stage(&chat, attach::pasted_name(), size, Source::Bytes(bytes));
                            ui.set_preview(id, pixels);
                            ui.refresh_attachments();
                            ui.focus_composer(&chat);
                        });
                    }
                    Err(e) => post(move |ui| {
                        tracing::warn!("immagine incollata: {e}");
                        ui.toast("L'immagine copiata non si riesce a incollare.");
                    }),
                });
                true
            }
        }
    }

    fn remove_attachment(&mut self, pane: usize, id: i32) {
        let Some(chat) = self.pane_chat(pane) else {
            return;
        };
        if let Some(list) = self.staged.get_mut(&chat) {
            list.retain(|f| f.id != id);
            if list.is_empty() {
                self.staged.remove(&chat);
            }
        }
        self.refresh_attachments();
        self.focus_composer(&chat);
    }

    /// Gives the keyboard to the composer of `chat`, if it is on screen.
    fn focus_composer(&mut self, chat: &str) {
        if let Some(i) = self.panes.iter().position(|p| p.chat == chat) {
            self.window.set_attach_pane(i as i32);
            self.window
                .set_attach_seq(self.window.get_attach_seq().wrapping_add(1));
        }
    }

    /// The chat that files dropped now would go to: the one under the
    /// mouse when the system says where it is, else the selected one.
    fn drop_pane(&self) -> i32 {
        if self.panes.is_empty() {
            return -1;
        }
        // The panes say which one is under the point, a moment later: the
        // timer asks again while the drag goes on.
        let under = if self.track_pointer() {
            self.window.get_drag_under()
        } else {
            -1
        };
        if under >= 0 && (under as usize) < self.panes.len() {
            under
        } else {
            self.window
                .get_focused_pane()
                .clamp(0, self.panes.len() as i32 - 1)
        }
    }

    /// Tells the window where the mouse is during a drag, when the system
    /// says (false: not known).
    fn track_pointer(&self) -> bool {
        match attach::pointer(self.window.window()) {
            Some((x, y)) => {
                self.window.set_drag_at(slint::LogicalPosition::new(x, y));
                true
            }
            None => false,
        }
    }

    fn drag_over(&mut self, on: bool) {
        self.window.set_dropping(on);
        self.drag_chat = None;
        self.track_pointer();
        if !on {
            self.drop_timer.stop();
            self.window.set_drag_chat(SharedString::new());
            return;
        }
        self.window.set_drop_pane(self.drop_pane());
        self.drop_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(60),
            || {
                with_ui(|ui| {
                    ui.track_pointer();
                    ui.follow_drag();
                    ui.window.set_drop_pane(ui.drop_pane());
                });
            },
        );
    }

    /// Files held over a chat of the list: after a short pause it opens in
    /// the selected place (or gets selected, if already on screen), so the
    /// drag can go on into it and drop the files there.
    fn follow_drag(&mut self) {
        const PAUSE: Duration = Duration::from_millis(350);
        let id = self.window.get_drag_chat().to_string();
        if id.is_empty() {
            self.drag_chat = None;
            return;
        }
        match &self.drag_chat {
            Some((held, since)) if *held == id => {
                if since.elapsed() >= PAUSE && !self.panes.iter().any(|p| p.chat == id) {
                    self.open_chat(&id, false);
                } else if let Some(i) = self.panes.iter().position(|p| p.chat == id) {
                    self.window.set_focused_pane(i as i32);
                }
            }
            _ => self.drag_chat = Some((id, std::time::Instant::now())),
        }
    }

    /// Files dropped all at once (Wayland hands them over together).
    #[cfg(target_os = "linux")]
    fn dropped_all(&mut self, paths: Vec<std::path::PathBuf>) {
        if paths.is_empty() {
            self.drag_over(false);
        }
        for path in paths {
            self.dropped(path);
        }
        crate::wayland_drop::forget();
    }

    fn dropped(&mut self, path: std::path::PathBuf) {
        let pane = if self.window.get_dropping() {
            self.drop_pane()
        } else {
            // The second and later files of one drop.
            self.window.get_drop_pane()
        };
        self.drag_over(false);
        let Some(chat) = (pane >= 0).then(|| self.pane_chat(pane as usize)).flatten() else {
            self.toast("Apri una chat per allegarci i file.");
            return;
        };
        self.window.set_drop_pane(pane);
        self.window.set_focused_pane(pane);
        self.stage_paths(&chat, vec![path]);
    }

    /// How long the trillo button of each pane still recharges; while one
    /// does, a timer redraws it ten times a second, then stops.
    fn refresh_trillo(&mut self) {
        let now = now_ms();
        let left: Vec<i64> = self
            .panes
            .iter()
            .map(|p| wait_left_ms(self.my_trillo_at(&p.chat), now))
            .collect();
        self.trillo_wait_model.set_vec(
            left.iter()
                .map(|&ms| ms as f32 / TRILLO_INTERVAL_MS as f32)
                .collect::<Vec<_>>(),
        );
        self.trillo_left_model.set_vec(
            left.iter()
                .map(|&ms| (ms as u64).div_ceil(1000) as i32)
                .collect::<Vec<_>>(),
        );
        let resting = left.iter().any(|&ms| ms > 0);
        if !resting {
            self.trillo_timer.stop();
        } else if !self.trillo_timer.running() {
            self.trillo_timer.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(100),
                || {
                    with_ui(|ui| ui.refresh_trillo());
                },
            );
        }
    }

    fn my_trillo_at(&self, chat: &str) -> Option<i64> {
        self.chats
            .iter()
            .find(|c| c.id == chat)
            .and_then(|c| c.my_trillo_at)
    }

    fn pane_chat(&self, pane: usize) -> Option<String> {
        self.panes.get(pane).map(|p| p.chat.clone())
    }

    /// The window was closed (its X or the system's).
    fn window_closed(&mut self) {
        if !self.settings.keep_running {
            // As before: Trillo ends with its window, or with the call
            // still open in its own window. After the window is gone.
            slint::Timer::single_shot(Duration::ZERO, quit_if_idle);
            return;
        }
        self.hidden = true;
        // The pointer leaves with the window: the X it was on is not still
        // lit when the window comes back.
        self.window
            .window()
            .dispatch_event(slint::platform::WindowEvent::PointerExited);
        // Nothing on screen: the engine stops reading the open chats'
        // messages again at each change; they come back with the window.
        self.command(Command::Show(vec![]));
        crate::tray::start();
        crate::tray::trim_soon();
        if !self.settings.tray_told {
            self.settings.tray_told = true;
            self.save_settings();
            notify::show(
                "Trillo resta attivo".into(),
                "Ti avviso qui quando arrivano messaggi, trilli e chiamate. Per chiuderlo del \
                 tutto: tasto destro sull'icona vicino all'orologio, «Esci da Trillo»."
                    .into(),
                bring_back,
            );
        }
    }

    /// Shows the window again, in front.
    fn bring_back(&mut self) {
        notify::raise(&self.window);
        if std::mem::take(&mut self.hidden) {
            // The open chats come back up to date, and are read now.
            self.shown_changed();
            self.read_shown();
            // Back from the clock: a release out meanwhile shows up now.
            crate::update::check_soon();
        }
    }

    /// Marks read the chats on screen that have something new.
    fn read_shown(&self) {
        for c in &self.chats {
            if (c.unread > 0 || c.trillo) && self.panes.iter().any(|p| p.chat == c.id) {
                self.command(Command::MarkRead(c.id.clone()));
            }
        }
    }

    fn shown_changed(&mut self) {
        // With the window closed nothing is on screen (see `window_closed`).
        self.command(Command::Show(if self.hidden {
            vec![]
        } else {
            self.panes.iter().map(|p| p.chat.clone()).collect()
        }));
        self.refresh_chats();
        self.refresh_replies();
        self.refresh_widgets();
    }

    fn open_chat(&mut self, chat: &str, side: bool) {
        if let Some(i) = self.panes.iter().position(|p| p.chat == chat) {
            self.window.set_focused_pane(i as i32);
            self.refresh_widgets();
            return;
        }
        let model = Rc::new(VecModel::<MessageItem>::default());
        let trilli = Rc::new(VecModel::<TrilloEntry>::default());
        let data = self.pane_header(
            chat,
            ModelRc::from(model.clone()),
            ModelRc::from(trilli.clone()),
        );
        let pane = Pane {
            chat: chat.to_string(),
            raw: vec![],
            model,
            trilli_raw: vec![],
            trilli,
            reply: None,
            editing: false,
            link: None,
        };
        let focused = (self.window.get_focused_pane().max(0) as usize).min(self.panes.len());
        if self.panes.is_empty() || (side && self.panes.len() < MAX_PANES) {
            self.panes.push(pane);
            self.pane_model.push(data);
            self.window.set_focused_pane(self.panes.len() as i32 - 1);
        } else {
            if side {
                self.toast("Al massimo quattro chat affiancate: sostituisco quella selezionata");
            }
            let i = focused.min(self.panes.len() - 1);
            self.panes[i] = pane;
            self.pane_model.set_row_data(i, data);
            self.window.set_focused_pane(i as i32);
        }
        self.shown_changed();
        self.command(Command::MarkRead(chat.to_string()));
    }

    /// A chat deleted for me leaves the screen too.
    fn drop_missing_panes(&mut self) {
        let before = self.panes.len();
        for i in (0..self.panes.len()).rev() {
            if !self.chats.iter().any(|c| c.id == self.panes[i].chat) {
                self.panes.remove(i);
                self.pane_model.remove(i);
            }
        }
        if self.panes.len() != before {
            let focused = self.window.get_focused_pane().max(0) as usize;
            self.window
                .set_focused_pane(focused.min(self.panes.len().saturating_sub(1)) as i32);
            self.shown_changed();
        }
    }

    fn close_pane(&mut self, pane: usize) {
        if pane < self.panes.len() && self.panes.len() > 1 {
            self.panes.remove(pane);
            self.pane_model.remove(pane);
            let focused = self.window.get_focused_pane().max(0) as usize;
            self.window
                .set_focused_pane(focused.min(self.panes.len() - 1) as i32);
            self.shown_changed();
        }
    }

    fn chat_menu(&mut self, chat: &str, action: &str) {
        let summary = self.chats.iter().find(|c| c.id == chat).cloned();
        match action {
            "here" => self.open_chat(chat, false),
            "side" => self.open_chat(chat, true),
            "trillo" => self.send_trillo(chat),
            "read" => self.command(Command::MarkRead(chat.into())),
            "pin" => self.command(Command::SetPinned {
                chat: chat.into(),
                pinned: !summary.is_some_and(|c| c.pinned),
            }),
            "mute" => self.command(Command::SetMuted {
                chat: chat.into(),
                muted: !summary.is_some_and(|c| c.muted),
            }),
            "archive" => {
                let Some(c) = summary else { return };
                let archived = !c.archived;
                self.command(Command::SetArchived {
                    chat: chat.into(),
                    archived,
                });
                self.toast(&if archived {
                    format!("«{}» archiviata", c.title)
                } else {
                    format!("«{}» è tornata tra le chat", c.title)
                });
            }
            "delete-me" | "leave" => self.command(Command::DeleteForMe(chat.into())),
            "delete-all" => self.command(Command::DeleteForEveryone(chat.into())),
            _ => {}
        }
    }

    fn send_text(&mut self, pane: usize, text: &str) {
        let text = text.trim_end();
        let Some(p) = self.panes.get_mut(pane) else {
            return;
        };
        let chat = p.chat.clone();
        // Files waiting go first, the message with the last one (an edit
        // or a reply leaves as a message of its own).
        let files = if p.editing {
            vec![]
        } else {
            self.staged.remove(&chat).unwrap_or_default()
        };
        let p = &mut self.panes[pane];
        let text = if text.trim().is_empty() { "" } else { text };
        if !files.is_empty() {
            let alone = p.reply.is_some();
            let count = files.len();
            for (i, f) in files.into_iter().enumerate() {
                let caption = if i + 1 == count && !alone {
                    text.to_string()
                } else {
                    String::new()
                };
                let chat = chat.clone();
                self.command(match f.source {
                    Source::Path(path) => Command::SendFile {
                        chat,
                        path,
                        caption,
                    },
                    Source::Bytes(bytes) => Command::SendBytes {
                        chat,
                        name: f.name,
                        bytes,
                        caption,
                    },
                });
            }
            self.refresh_attachments();
            if !alone {
                return;
            }
        }
        if text.is_empty() {
            return;
        }
        let p = &mut self.panes[pane];
        let target = p.reply.take().map(|r| r.0);
        let editing = std::mem::take(&mut p.editing);
        self.refresh_replies();
        let body = match target {
            Some(target) if editing => Body::Edit {
                target,
                text: text.to_string(),
            },
            reply_to => Body::Text {
                text: text.to_string(),
                reply_to,
                forwarded_from: None,
                link: None,
            },
        };
        let job = if editing {
            None
        } else {
            self.link_job(pane, text)
        };
        if let Some(p) = self.panes.get_mut(pane) {
            p.link = None;
        }
        self.refresh_links();
        match job {
            Some(link) => self.command(Command::SendLinked { chat, body, link }),
            None => self.command(Command::Send { chat, body }),
        }
    }

    /// The voice message `id` on screen in `pane`.
    fn voice_of(&self, pane: usize, id: &str) -> Option<(String, FileRef, u32)> {
        let m = self
            .panes
            .get(pane)?
            .raw
            .iter()
            .find(|m| m.content.id == id)?;
        match &m.content.body {
            Body::Voice {
                file, duration_ms, ..
            } => Some((id.to_string(), file.clone(), *duration_ms)),
            _ => None,
        }
    }

    fn toggle_voice(&mut self, pane: usize, id: &str) {
        let Some((id, file, duration)) = self.voice_of(pane, id) else {
            return;
        };
        match self.voice.toggle(&self.window, &id, &file, duration) {
            Ok(Some(file)) => self.command(Command::LoadVoice(file)),
            Ok(None) => {}
            Err(e) => self.toast(&format!("Audio non disponibile: {e}")),
        }
    }

    fn message(&self, pane: usize, id: &str) -> Option<&Message> {
        self.panes
            .get(pane)?
            .raw
            .iter()
            .find(|m| m.content.id == id)
    }

    fn message_menu(&mut self, pane: usize, id: &str, at: slint::LogicalPosition) {
        let Some(item) = self
            .panes
            .get(pane)
            .and_then(|p| p.model.iter().find(|m| m.id == id))
        else {
            return;
        };
        // System lines, trilli, calls and events have no menu.
        if item.deleted || (4..=7).contains(&item.kind) {
            return;
        }
        let keepable = self.message(pane, id).is_some_and(|m| {
            matches!(&m.content.body, Body::Sticker { file, .. } if !self.stickers.has(&file.blob))
        });
        let saveable = item.kind == 1;
        self.window.set_msg_menu(MessageMenu {
            pane: pane as i32,
            id: item.id.clone(),
            at,
            mine: item.mine,
            editable: item.editable,
            copyable: item.copyable,
            forwardable: item.forwardable,
            keepable,
            saveable,
        });
    }

    fn message_action(&mut self, pane: usize, id: &str, action: &str) {
        let Some(m) = self.message(pane, id).cloned() else {
            return;
        };
        let Some(chat) = self.pane_chat(pane) else {
            return;
        };
        match action {
            "reply" => self.set_reply(pane, Some(id)),
            "copy" => {
                let text = match &m.content.body {
                    Body::Text { text, .. } => text.clone(),
                    Body::File { caption, .. } => caption.clone(),
                    _ => return,
                };
                match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
                    Ok(()) => self.toast("Testo copiato"),
                    Err(e) => self.toast(&format!("Appunti non disponibili: {e}")),
                }
            }
            "edit" => {
                let Body::Text { text, .. } = &m.content.body else {
                    return;
                };
                if let Some(p) = self.panes.get_mut(pane) {
                    p.reply = Some((id.to_string(), format!("Modifica: {}", m.content.preview())));
                    p.editing = true;
                }
                self.refresh_replies();
                self.window.set_fill_text(text.clone().into());
                self.window.set_fill_pane(pane as i32);
                self.window.set_fill_seq(self.window.get_fill_seq() + 1);
            }
            "delete" if m.sender == self.me => self.command(Command::Send {
                chat,
                body: Body::Delete {
                    target: id.to_string(),
                },
            }),
            "delete-me" => self.command(Command::HideMessage {
                chat,
                id: id.to_string(),
            }),
            "copy-file" => {
                if let Body::File { file, .. } = &m.content.body {
                    self.copy_file(file.clone());
                }
            }
            "drag-out" => self.drag_out(&m.content.body),
            "save" => self.save_file(pane, id),
            "download" => self.download(pane, id),
            "keep-sticker" => {
                let Body::Sticker { file, label } = &m.content.body else {
                    return;
                };
                match self.stickers.keep(file, label) {
                    Ok(true) => self.toast("Aggiunto ai tuoi adesivi"),
                    Ok(false) => self.toast("È già tra i tuoi adesivi"),
                    Err(e) => self.toast(&format!("Adesivo non aggiunto: {e}")),
                }
            }
            _ => {}
        }
    }

    /// Sends a copy of a message to another chat, saying who wrote it.
    fn forward(&mut self, pane: usize, id: &str, to: &str) {
        let Some(m) = self.message(pane, id).cloned() else {
            return;
        };
        let author = if m.sender == self.me {
            self.settings.name.clone()
        } else {
            self.name_of(&m.sender)
        };
        let body = match m.content.body {
            Body::Text {
                text,
                forwarded_from,
                link,
                ..
            } => Body::Text {
                text,
                reply_to: None,
                forwarded_from: Some(forwarded_from.unwrap_or(author)),
                link,
            },
            Body::File {
                file,
                caption,
                forwarded_from,
            } => Body::File {
                file,
                caption,
                forwarded_from: Some(forwarded_from.unwrap_or(author)),
            },
            body @ (Body::Voice { .. } | Body::Sticker { .. }) => body,
            _ => return,
        };
        self.command(Command::Send {
            chat: to.to_string(),
            body,
        });
        let title = self
            .chats
            .iter()
            .find(|c| c.id == to)
            .map(|c| c.title.clone())
            .unwrap_or_default();
        self.toast(&format!("Inoltrato a {title}"));
    }

    fn send_trillo(&mut self, chat: &str) {
        let now = now_ms();
        let wait = wait_left_ms(self.my_trillo_at(chat), now);
        if wait > 0 {
            let secs = (wait as u64).div_ceil(1000);
            self.toast(&format!(
                "Un trillo al minuto: il prossimo tra {secs} {}",
                if secs == 1 { "secondo" } else { "secondi" }
            ));
            return;
        }
        self.command(Command::Send {
            chat: chat.to_string(),
            body: Body::Trillo,
        });
        // The button starts recharging now, before the chat list comes back.
        if let Some(c) = self.chats.iter_mut().find(|c| c.id == chat) {
            c.my_trillo_at = Some(now);
        }
        self.refresh_trillo();
        self.toast("Trillo inviato");
    }

    fn set_reply(&mut self, pane: usize, id: Option<&str>) {
        let Some(p) = self.panes.get_mut(pane) else {
            return;
        };
        p.editing = false;
        p.reply = id.and_then(|id| {
            let m = p.raw.iter().find(|m| m.content.id == id)?;
            let who = if m.sender == self.me {
                "te".to_string()
            } else {
                self.users
                    .get(&m.sender)
                    .map(|u| u.name.clone())
                    .unwrap_or_default()
            };
            Some((
                id.to_string(),
                format!("Rispondi a {who}: {}", m.content.preview()),
            ))
        });
        self.refresh_replies();
    }

    fn vote(&mut self, pane: usize, id: &str, option: u16) {
        let Some(p) = self.panes.get(pane) else {
            return;
        };
        let Some(m) = p.raw.iter().find(|m| m.content.id == id) else {
            return;
        };
        let Body::Poll { multiple, .. } = &m.content.body else {
            return;
        };
        let mine = m.tally.as_ref().map(|t| t.mine.clone()).unwrap_or_default();
        let choices = if *multiple {
            let mut c = mine.clone();
            if let Some(pos) = c.iter().position(|o| *o == option) {
                c.remove(pos);
            } else {
                c.push(option);
                c.sort();
            }
            c
        } else if mine == [option] {
            vec![]
        } else {
            vec![option]
        };
        self.command(Command::Send {
            chat: p.chat.clone(),
            body: Body::Vote {
                poll: id.to_string(),
                choices,
            },
        });
    }

    /// A click on a file: a photo opens large, a video plays there, a
    /// PDF or a text file in the reader, any other file asks where to save
    /// it.
    fn file_clicked(&mut self, pane: usize, id: &str) {
        let file = match self.message(pane, id).map(|m| &m.content.body) {
            Some(Body::File { file, .. }) => file.clone(),
            _ => return self.save_file(pane, id),
        };
        self.open_file(file);
    }

    /// A shared file clicked: a photo opens large, a video plays there, a
    /// document in Trillo or in the program chosen for it.
    fn open_file(&mut self, file: FileRef) {
        if self.viewing.is_none() {
            self.viewer_since = std::time::Instant::now();
        }
        match media::kind(&file) {
            media::Kind::Photo if !self.media.unreadable(&file.blob) => {
                let title = format!("{} · {}", file.name, human_size(file.size));
                if self.media.view(&file, &title) {
                    self.command(Command::LoadChatPhoto(file.clone()));
                }
                self.viewing = Some(file);
            }
            media::Kind::Video => {
                let title = format!("{} · {}", file.name, human_size(file.size));
                if self.watch.open(&file, &title) {
                    self.command(Command::PlayVideo(file.clone()));
                }
                self.viewing = Some(file);
            }
            _ => {
                let class = opener::Class::of(&file);
                match (class, self.opener(class)) {
                    // Already saved: its folder, not the dialog again.
                    (opener::Class::Other, opener::Opener::Trillo) => {
                        match self.saves.get(&file.blob) {
                            Some(Some(path)) => self.reveal(&path),
                            Some(None) => {}
                            None => save_dialog(file),
                        }
                    }
                    (_, opener::Opener::Trillo) => {
                        let kind = trillo_docs::kind(&file.name, &file.mime);
                        let d = self.window.global::<Doc>();
                        d.set_can_open_outside(opener::copy_path(&file).is_some());
                        d.set_open_outside_label("Apri con il programma del computer".into());
                        if self.docs.view(&file, kind) {
                            self.command(Command::LoadDocument(file));
                        }
                    }
                    (_, other) => self.open_outside(file, other),
                }
            }
        }
    }

    /// A photo, video, file or the words of a message dragged out of the
    /// chat (see `drag_out.rs`).
    fn drag_out(&mut self, body: &Body) {
        use crate::drag_out::{Started, What};
        let what = match body {
            Body::Text { text, .. } if !text.is_empty() => What::Text(text.clone()),
            Body::File { file, .. } => {
                let Some(path) = opener::clip_path(file) else {
                    self.toast(&format!("«{}» non si può trascinare: salvalo", file.name));
                    return;
                };
                let engine = self.engine.clone();
                let file = file.clone();
                What::File {
                    name: file.name.clone(),
                    ready: path.is_file().then_some(path),
                    fetch: Box::new(move || {
                        let (reply, answer) = std::sync::mpsc::channel();
                        engine
                            .as_ref()
                            .and_then(|e| {
                                e.send(Command::PrepareDrag {
                                    file: file.clone(),
                                    reply,
                                })
                                .ok()
                            })
                            .ok_or_else(|| {
                                format!("«{}» non scaricato: Trillo si chiude", file.name)
                            })?;
                        answer
                            .recv_timeout(Duration::from_secs(600))
                            .map_err(|_| format!("«{}» non scaricato in tempo", file.name))?
                    }),
                }
            }
            _ => return,
        };
        let name = match &what {
            What::File {
                name, ready: None, ..
            } => Some(name.clone()),
            _ => None,
        };
        match crate::drag_out::start(self.window.window(), what, notice) {
            Started::Yes => drag_ended(),
            Started::Preparing => {
                if let Some(name) = name {
                    self.toast(&format!("Preparo «{name}»…"));
                }
            }
            Started::No => {
                self.toast("Qui non si può trascinare fuori: usa Copia dal tasto destro")
            }
        }
    }

    /// "Copia" on a photo, video or file: the file goes on the clipboard,
    /// to be pasted into a folder, a mail or another program.
    fn copy_file(&mut self, file: FileRef) {
        if opener::clip_path(&file).is_some_and(|p| !p.is_file()) {
            self.toast(&format!("Copio «{}»…", file.name));
        }
        self.command(Command::CopyFile(file));
    }

    /// The arrow on a file's bubble: the file goes straight into the
    /// Download folder; once there, the arrow shows the folder.
    fn download(&mut self, pane: usize, id: &str) {
        let Some(Body::File { file, .. }) = self.message(pane, id).map(|m| m.content.body.clone())
        else {
            return;
        };
        match self.saves.get(&file.blob) {
            Some(None) => {}
            Some(Some(path)) => self.reveal(&path),
            None => {
                self.saves.pending(&file.blob);
                self.refresh_save(&file.blob);
                self.command(Command::Download(file));
            }
        }
    }

    /// Opens the folder of a file already saved, with the file selected.
    fn reveal(&mut self, path: &std::path::Path) {
        if let Err(e) = opener::reveal(path) {
            self.toast(&format!("Cartella non aperta: {e}"));
        }
    }

    /// A download into the Download folder ended.
    fn downloaded(&mut self, blob: &str, saved: Result<std::path::PathBuf, String>) {
        match saved {
            Ok(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let folder = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                self.toast(&format!("{name} salvato nella cartella {folder}"));
                self.saves.done(blob, path);
            }
            Err(e) => {
                self.saves.forget(blob);
                self.toast(&e);
            }
        }
        self.refresh_save(blob);
    }

    fn fill_save(&self, item: &mut MessageItem, file: &FileRef) {
        (item.file_save, item.file_where) = match self.saves.get(&file.blob) {
            None => (0, SharedString::new()),
            Some(None) => (1, SharedString::new()),
            Some(Some(path)) => (
                2,
                match path.parent().and_then(|p| p.file_name()) {
                    Some(dir) => format!("Salvato in {}", dir.to_string_lossy()).into(),
                    None => "Salvato".into(),
                },
            ),
        };
    }

    /// Shows the state of a download on every bubble of that file.
    fn refresh_save(&self, blob: &str) {
        for p in &self.panes {
            for (i, m) in p.raw.iter().enumerate() {
                if let Body::File { file, .. } = &m.content.body
                    && file.blob == blob
                    && !m.deleted
                    && let Some(mut row) = p.model.row_data(i)
                    && row.kind == 1
                {
                    self.fill_save(&mut row, file);
                    p.model.set_row_data(i, row);
                }
            }
        }
    }

    fn save_file(&mut self, pane: usize, id: &str) {
        let file = self.panes.get(pane).and_then(|p| {
            p.raw
                .iter()
                .find(|m| m.content.id == id)
                .and_then(|m| match &m.content.body {
                    Body::File { file, .. } | Body::Voice { file, .. } => Some(file.clone()),
                    _ => None,
                })
        });
        let Some(file) = file else { return };
        save_dialog(file);
    }

    fn start_chat(&mut self, title: &str) {
        let members: Vec<String> = self.selected.drain().collect();
        self.refresh_colleagues();
        match members.len() {
            0 => self.toast("Scegli almeno un collega"),
            1 if title.is_empty() => self.command(Command::OpenDirect(members[0].clone())),
            _ => {
                let title = if title.is_empty() {
                    let mut names: Vec<String> = members.iter().map(|m| self.name_of(m)).collect();
                    names.sort();
                    names.join(", ")
                } else {
                    title.to_string()
                };
                self.command(Command::CreateGroup { title, members });
            }
        }
    }

    fn join_call(&mut self, chat: &str, video: bool, announce: bool) {
        self.voice.stop_effect();
        self.pending_call = Some(chat.to_string());
        self.command(Command::JoinCall {
            chat: chat.to_string(),
            video,
            announce,
        });
    }

    fn start_call(&mut self, chat: &str, ticket: trillo_core::client::CallTicket, video: bool) {
        let title = self
            .chats
            .iter()
            .find(|c| c.id == chat)
            .map(|c| c.title.clone())
            .unwrap_or_else(|| "Chiamata".into());
        let config = crate::config::Config {
            mode: crate::config::Mode::Direct {
                url: ticket.url,
                token: ticket.token,
            },
            room: chat.to_string(),
            name: self.window.get_me_name().to_string(),
            key: None,
            call_key: Some(ticket.key),
            title: Some(title),
            camera: video,
            dark: self.settings.dark,
        };
        if let Err(e) = crate::call::open(config) {
            self.toast(&format!("chiamata non avviata: {e}"));
        }
    }

    fn set_messages(&mut self, chat: &str, messages: Vec<Message>, read_by_last: u32) {
        // Trilli do not fill the chat: the bell counts those of today.
        let (trilli, messages): (Vec<Message>, Vec<Message>) = messages
            .into_iter()
            .partition(|m| matches!(m.content.body, Body::Trillo));
        let rows = self.message_items(chat, &messages, read_by_last);
        // The stickers whose picture is not here yet are fetched: from the
        // disk, or from the server the first time. Photos too.
        for m in messages.iter().filter(|m| !m.deleted) {
            if let Body::File { file, .. } = &m.content.body
                && media::kind(file) == media::Kind::Photo
                && self.media.want(file)
            {
                self.command(Command::LoadChatPhoto(file.clone()));
            }
            if let Body::Sticker { file, .. } = &m.content.body
                && self.stickers.want(file)
            {
                self.command(Command::LoadSticker(file.clone()));
            }
            if let Body::Text {
                link:
                    Some(trillo_core::content::LinkPreview {
                        image: Some(file), ..
                    }),
                ..
            } = &m.content.body
                && self.media.want(file)
            {
                self.command(Command::LoadChatPhoto(file.clone()));
            }
        }
        for p in self.panes.iter_mut().filter(|p| p.chat == chat) {
            p.raw = messages.clone();
            p.trilli_raw = trilli.clone();
            sync_model_by(&p.model, rows.clone(), same_message);
        }
        for i in 0..self.panes.len() {
            if self.panes[i].chat == chat {
                self.fill_trilli(i);
            }
        }
        self.refresh_widgets();
        if let Some((c, id)) = self.file_search.pending_jump.clone()
            && c == chat
            && let Some(pane) = self.panes.iter().position(|p| p.chat == chat)
            && self.panes[pane].raw.iter().any(|m| m.content.id == id)
        {
            self.file_search.pending_jump = None;
            self.jump_to(pane, &id);
        }
    }

    // ---- search over the files of a chat ----------------------------------

    /// From the files widget: the panel opens on the chat in front.
    fn files_start(&mut self) {
        let focused = self.window.get_focused_pane().max(0) as usize;
        let Some(chat) = self.pane_chat(focused) else {
            return;
        };
        let title = self
            .window
            .get_panes()
            .row_data(focused)
            .map(|p| p.title.to_string())
            .unwrap_or_default();
        if self.file_search.chat != chat {
            self.file_search.chat = chat.clone();
            self.file_search.messages.clear();
            self.file_search.entries.clear();
        }
        for blob in std::mem::take(&mut self.file_search.failed) {
            self.file_search.asked.remove(&blob);
        }
        let g = self.window.global::<Fil>();
        g.set_chat_title(title.into());
        g.set_query("".into());
        g.set_kind(0);
        g.set_who("".into());
        g.set_inside(true);
        g.set_open(true);
        self.files_render();
        self.command(Command::Files(chat));
    }

    fn files_loaded(&mut self, chat: &str, messages: Vec<Message>) {
        if chat != self.file_search.chat {
            return;
        }
        self.file_search.entries = messages
            .iter()
            .filter_map(|m| match &m.content.body {
                Body::File { file, .. } => Some(files::Entry {
                    name: file.name.clone(),
                    who: self.sender_name(&m.sender),
                    sender: m.sender.clone(),
                    kind: files::kind_of(&file.name),
                    blob: file.blob.clone(),
                    pdf: files::reader_of(&file.name, file.size) == Some(files::Reader::Pdf),
                }),
                _ => None,
            })
            .collect();
        self.file_search.messages = messages
            .into_iter()
            .filter(|m| matches!(m.content.body, Body::File { .. }))
            .collect();
        // The people who sent files: me first, then by name.
        let mut people: Vec<FilePerson> = Vec::new();
        for e in &self.file_search.entries {
            if !people.iter().any(|p| p.id == e.sender) {
                people.push(FilePerson {
                    id: e.sender.clone().into(),
                    name: e.who.clone().into(),
                });
            }
        }
        people.sort_by_key(|p| (p.id != self.me, p.name.to_lowercase()));
        self.window
            .global::<Fil>()
            .set_people(ModelRc::new(VecModel::from(people)));
        self.files_render();
    }

    fn sender_name(&self, sender: &str) -> String {
        if sender == self.me {
            "Tu".into()
        } else {
            self.name_of(sender)
        }
    }

    /// The results for what the panel asks now; the words of the files
    /// not read yet are asked for, and the list follows as they arrive.
    fn files_render(&mut self) {
        let g = self.window.global::<Fil>();
        if !g.get_open() {
            return;
        }
        let filter = files::Filter {
            query: g.get_query().to_string(),
            kind: g.get_kind(),
            who: g.get_who().to_string(),
            inside: g.get_inside(),
        };
        let who_name = self
            .file_search
            .entries
            .iter()
            .find(|e| e.sender == filter.who)
            .map(|e| e.who.clone())
            .unwrap_or_default();
        g.set_who_name(who_name.into());
        let hits = files::search(&self.file_search.entries, &self.file_search.texts, &filter);
        let rows: Vec<FoundFile> = hits
            .iter()
            .take(300)
            .filter_map(|h| {
                let m = self.file_search.messages.get(h.index)?;
                let Body::File { file, .. } = &m.content.body else {
                    return None;
                };
                let (inside, place, parts) = match &h.inside {
                    Some((place, parts)) => (true, place.clone(), parts.clone()),
                    None => (false, String::new(), files::Parts::default()),
                };
                Some(FoundFile {
                    id: m.content.id.clone().into(),
                    ext: extension(&file.name).into(),
                    name_pre: h.name.pre.clone().into(),
                    name_hit: h.name.hit.clone().into(),
                    name_post: h.name.post.clone().into(),
                    who_pre: h.who.pre.clone().into(),
                    who_hit: h.who.hit.clone().into(),
                    who_post: h.who.post.clone().into(),
                    meta: format!(" · {} · {}", short_time(m.at), human_size(file.size)).into(),
                    inside,
                    in_place: place.into(),
                    in_pre: parts.pre.into(),
                    in_hit: parts.hit.into(),
                    in_post: parts.post.into(),
                })
            })
            .collect();
        let everything =
            filter.query.trim().is_empty() && filter.kind == 0 && filter.who.is_empty();
        let status = if self.file_search.entries.is_empty() && self.file_search.messages.is_empty()
        {
            "Leggo i file della chat…".to_string()
        } else if everything {
            match hits.len() {
                1 => "Un file".to_string(),
                n => format!("Tutti i {n} file, dal più recente"),
            }
        } else {
            match hits.len() {
                1 => "1 file trovato".to_string(),
                n => format!("{n} file trovati"),
            }
        };
        g.set_status(status.into());
        g.set_results(ModelRc::new(VecModel::from(rows)));

        // The words inside: read only when they can matter.
        let mut reading = String::new();
        if filter.inside && !files::words(&filter.query).is_empty() {
            let readable: Vec<&Message> = self
                .file_search
                .messages
                .iter()
                .filter(|m| match &m.content.body {
                    Body::File { file, .. } => files::reader_of(&file.name, file.size).is_some(),
                    _ => false,
                })
                .collect();
            let wanted: Vec<FileRef> = readable
                .iter()
                .filter_map(|m| match &m.content.body {
                    Body::File { file, .. } if !self.file_search.asked.contains(&file.blob) => {
                        Some(file.clone())
                    }
                    _ => None,
                })
                .collect();
            let done = readable
                .iter()
                .filter(|m| match &m.content.body {
                    Body::File { file, .. } => self.file_search.texts.has(&file.blob),
                    _ => false,
                })
                .count();
            let failed = readable
                .iter()
                .filter(|m| match &m.content.body {
                    Body::File { file, .. } => self.file_search.failed.contains(&file.blob),
                    _ => false,
                })
                .count();
            if done + failed < readable.len() {
                reading = format!("leggo dentro i documenti, {done} di {}", readable.len());
            } else if failed > 0 {
                reading = match failed {
                    1 => "un documento non si è potuto scaricare".to_string(),
                    n => format!("{n} documenti non si sono potuti scaricare"),
                };
            }
            if !wanted.is_empty() {
                for f in &wanted {
                    self.file_search.asked.insert(f.blob.clone());
                }
                self.command(Command::ReadTexts {
                    files: wanted,
                    done: TextSink(Box::new(|blob, text| {
                        post(move |ui| ui.file_text(blob, text));
                    })),
                });
            }
        }
        self.window.global::<Fil>().set_reading(reading.into());
    }

    fn file_text(&mut self, blob: String, text: Result<Option<String>, ()>) {
        match text {
            Ok(text) => self.file_search.texts.put(blob, text),
            Err(()) => {
                self.file_search.failed.insert(blob);
            }
        }
        self.files_render();
    }

    fn files_open(&mut self, id: &str) {
        let file = self
            .file_search
            .messages
            .iter()
            .find_map(|m| match &m.content.body {
                Body::File { file, .. } if m.content.id == id => Some(file.clone()),
                _ => None,
            });
        if let Some(file) = file {
            self.open_file(file);
        }
    }

    /// "Vai al messaggio": the panel closes and the chat shows the message,
    /// reaching further back first if it is older than the screen.
    fn files_goto(&mut self, id: &str) {
        self.window.global::<Fil>().set_open(false);
        let chat = self.file_search.chat.clone();
        let focused = self.window.get_focused_pane().max(0) as usize;
        let pane = if self.pane_chat(focused).as_deref() == Some(chat.as_str()) {
            Some(focused)
        } else {
            self.panes.iter().position(|p| p.chat == chat)
        };
        let Some(pane) = pane else {
            return;
        };
        if self.panes[pane].raw.iter().any(|m| m.content.id == id) {
            return self.jump_to(pane, id);
        }
        let Some(seq) = self
            .file_search
            .messages
            .iter()
            .find(|m| m.content.id == id)
            .map(|m| m.seq)
        else {
            return;
        };
        self.file_search.pending_jump = Some((chat.clone(), id.to_string()));
        self.command(Command::Reach { chat, seq });
    }

    fn jump_to(&mut self, pane: usize, id: &str) {
        self.file_search.jump_seq += 1;
        self.window.set_focused_pane(pane as i32);
        self.window.set_jump_pane(pane as i32);
        self.window.set_jump_id(id.into());
        self.window.set_jump_seq(self.file_search.jump_seq);
    }

    /// The list under the bell of a pane: the trilli of today, the latest first.
    fn fill_trilli(&self, pane: usize) {
        let Some(p) = self.panes.get(pane) else {
            return;
        };
        let group = self
            .chats
            .iter()
            .find(|c| c.id == p.chat)
            .is_some_and(|c| c.kind != ChatKind::Direct);
        let today = Local::now().date_naive();
        let entries: Vec<TrilloEntry> = p
            .trilli_raw
            .iter()
            .rev()
            .filter(|m| {
                Local
                    .timestamp_millis_opt(m.at)
                    .single()
                    .is_some_and(|d| d.date_naive() == today)
            })
            .map(|m| {
                let mine = m.sender == self.me;
                let text = if mine {
                    "Hai mandato un trillo".to_string()
                } else {
                    let who = first_name(&self.name_of(&m.sender));
                    if group {
                        format!("{who} ha mandato un trillo")
                    } else {
                        format!("{who} ti ha mandato un trillo")
                    }
                };
                TrilloEntry {
                    mine,
                    text: text.into(),
                    time: clock(m.at).into(),
                }
            })
            .collect();
        let same = entries.len() == p.trilli.row_count()
            && entries.iter().zip(p.trilli.iter()).all(|(a, b)| *a == b);
        if !same {
            p.trilli.set_vec(entries);
        }
    }

    /// A profile photo arrived: the bubbles of its owner show it.
    fn refresh_pane_messages(&self) {
        for p in &self.panes {
            for (i, m) in p.raw.iter().enumerate() {
                if m.sender == self.me || m.sender.is_empty() {
                    continue;
                }
                let photo = self.photo(&m.sender);
                if let Some(mut row) = p.model.row_data(i)
                    && row.photo != photo
                {
                    row.photo = photo;
                    p.model.set_row_data(i, row);
                }
            }
        }
    }

    /// The photo thread has a photo ready (or found it is not one).
    fn photo_loaded(&mut self, loaded: media::Loaded) {
        let Some(blob) = self.media.loaded(loaded) else {
            return;
        };
        // Rows and messages go one to one.
        for p in &self.panes {
            for (i, m) in p.raw.iter().enumerate() {
                if let Body::File { file, .. } = &m.content.body
                    && file.blob == blob
                    && !m.deleted
                    && let Some(mut row) = p.model.row_data(i)
                    && row.kind == 1
                {
                    self.fill_media(&mut row, file);
                    p.model.set_row_data(i, row);
                }
                if let Body::Text { link: Some(l), .. } = &m.content.body
                    && l.image.as_ref().is_some_and(|f| f.blob == blob)
                    && !m.deleted
                    && let Some(mut row) = p.model.row_data(i)
                    && row.link
                {
                    self.fill_link(&mut row, l);
                    p.model.set_row_data(i, row);
                }
            }
        }
    }

    /// The preview tile of a text's link.
    fn fill_link(&self, item: &mut MessageItem, l: &trillo_core::content::LinkPreview) {
        let domain = links::domain(&l.url);
        item.link = true;
        item.link_url = l.url.clone().into();
        item.link_title = l.title.clone().into();
        item.link_text = l.description.clone().into();
        item.link_site = if l.site.is_empty() {
            domain.clone()
        } else {
            l.site.clone()
        }
        .into();
        item.link_letter = letter_of(&domain).into();
        item.link_hue = hue(&domain);
        item.link_has_picture = l.image.is_some();
        item.link_picture = l
            .image
            .as_ref()
            .and_then(|f| self.media.shown(&f.blob))
            .map(|shown| shown.picture)
            .unwrap_or_default();
    }

    /// How a file shows: as a photo, a video or a file.
    fn fill_media(&self, item: &mut MessageItem, file: &FileRef) {
        item.media = match media::kind(file) {
            media::Kind::Photo if !self.media.unreadable(&file.blob) => 1,
            media::Kind::Video => 2,
            _ => 0,
        };
        if item.media != 1 {
            item.picture = Default::default();
            return;
        }
        match self.media.shown(&file.blob) {
            Some(shown) => {
                item.picture = shown.picture;
                item.picture_width = shown.width;
                item.picture_height = shown.height;
                item.picture_note = Default::default();
            }
            None => {
                let (w, h) = media::fit(0, 0);
                item.picture = Default::default();
                item.picture_width = w;
                item.picture_height = h;
                item.picture_note = if file.size > media::LARGEST_SHOWN {
                    format!("Foto · {} · clic per vederla", human_size(file.size))
                } else {
                    "Caricamento…".to_string()
                }
                .into();
            }
        }
    }

    /// The picture thread has a picture ready.
    fn sticker_loaded(&mut self, loaded: stickers::Loaded) {
        let Some(blob) = self.stickers.loaded(loaded) else {
            return;
        };
        let Some(picture) = self.stickers.picture(&blob) else {
            return;
        };
        // Rows and messages go one to one.
        for p in &self.panes {
            for (i, m) in p.raw.iter().enumerate() {
                let shows =
                    matches!(&m.content.body, Body::Sticker { file, .. } if file.blob == blob);
                if shows
                    && !m.deleted
                    && let Some(mut row) = p.model.row_data(i)
                    && row.kind == 8
                {
                    row.sticker = picture.clone();
                    p.model.set_row_data(i, row);
                }
            }
        }
    }

    /// Sends one of my stickers to the chat of a pane.
    fn send_sticker(&mut self, pane: i32, id: &str) {
        let Some(chat) = usize::try_from(pane).ok().and_then(|p| self.pane_chat(p)) else {
            self.toast("Apri una chat per mandare l'adesivo");
            return;
        };
        match self.stickers.sending(id) {
            Ok(s) => {
                self.command(Command::SendSticker {
                    chat,
                    sticker: id.to_string(),
                    png: s.png,
                    known: s.known,
                    label: s.label,
                });
                // Like a message just written, it is shown at once.
                let stk = self.window.global::<Stk>();
                stk.set_sent_pane(pane);
                stk.set_sent_seq(stk.get_sent_seq().wrapping_add(1));
            }
            Err(e) => self.toast(&format!("Adesivo non inviato: {e}")),
        }
    }

    /// What opens a kind of file, as saved.
    fn opener(&mut self, class: opener::Class) -> opener::Opener {
        opener::Opener::parse(self.opener_slot(class))
    }

    fn opener_slot(&mut self, class: opener::Class) -> &mut String {
        match class {
            opener::Class::Pdf => &mut self.settings.open_pdf,
            opener::Class::Text => &mut self.settings.open_text,
            opener::Class::Other => &mut self.settings.open_other,
        }
    }

    /// The rows of Impostazioni > File.
    fn refresh_openers(&mut self) {
        use opener::Class;
        let rows: Vec<OpenerRow> = [
            (Class::Pdf, "PDF", "Preventivi, contratti, fatture", "Anteprima di Trillo"),
            (
                Class::Text,
                "Testo e tabelle",
                "TXT, CSV, JSON, log e codice",
                "Anteprima di Trillo",
            ),
            (
                Class::Other,
                "Altri documenti",
                "Word, Excel, PowerPoint, LibreOffice, archivi ZIP. Programmi e script non si aprono mai: si salvano.",
                "Chiedi dove salvarli",
            ),
        ]
        .into_iter()
        .map(|(class, label, desc, first)| {
            let o = self.opener(class);
            OpenerRow {
                id: class.id().into(),
                label: label.into(),
                desc: desc.into(),
                how: o.id().into(),
                first: first.into(),
                program: o.program_name().into(),
            }
        })
        .collect();
        self.window
            .global::<Opz>()
            .set_openers(ModelRc::new(VecModel::from(rows)));
        self.refresh_backup();
    }

    /// Hands `file` to another program, or says why it cannot be.
    fn open_outside(&mut self, file: FileRef, opener: opener::Opener) {
        let opener = match opener {
            opener::Opener::Trillo => opener::Opener::System,
            o => o,
        };
        match opener::copy_path(&file) {
            Some(path) => {
                self.toast(&format!("Apro «{}»…", file.name));
                self.command(Command::OpenOutside { file, path, opener });
            }
            None => {
                self.toast(
                    "Questo tipo di file non si apre con altri programmi: scegli dove salvarlo",
                );
                save_dialog(file);
            }
        }
    }

    /// The folder of the monthly backup of files, chosen or taken away.
    fn set_backup(&mut self, folder: Option<std::path::PathBuf>) {
        self.settings.backup_dir = folder
            .as_ref()
            .map(|f| f.display().to_string())
            .unwrap_or_default();
        self.save_settings();
        self.refresh_backup();
        self.command(Command::Backup(folder));
        if !self.settings.backup_dir.is_empty() {
            self.toast("Backup attivo: i mesi finiti arrivano tra poco, gli altri a fine mese.");
        }
    }

    /// The backup rows of Impostazioni > File.
    fn refresh_backup(&self) {
        let g = self.window.global::<Opz>();
        g.set_backup_folder(self.settings.backup_dir.clone().into());
        g.set_chat_password_set(self.settings.chat_key().is_some());
        g.set_chat_backup_at(self.settings.chat_backup_at.clone().into());
    }

    /// The password of the chats' backup, chosen (or changed): its key is
    /// kept, the password itself not.
    fn set_chat_password(&mut self, password: &str) {
        if self.me.is_empty() {
            self.toast("Aspetta che Trillo sia collegato al server, poi riprova.");
            return;
        }
        let key = match trillo_core::chat_backup::BackupKey::from_password(password, &self.me) {
            Ok(key) => key,
            Err(e) => {
                let mut chars = e.chars();
                let first: String = chars
                    .next()
                    .into_iter()
                    .flat_map(char::to_uppercase)
                    .collect();
                self.toast(&format!("{first}{}.", chars.as_str()));
                return;
            }
        };
        self.settings.chat_backup_key = key.to_hex();
        self.save_settings();
        self.refresh_backup();
        self.command(Command::ChatKey(Some(key)));
        self.toast(if self.settings.backup_dir.is_empty() {
            "Password salvata: scegli anche la cartella del backup."
        } else {
            "Password salvata: salvo subito le chat nella cartella del backup."
        });
    }

    fn save_settings(&self) {
        if let Err(e) = settings::save(&self.settings) {
            tracing::warn!("impostazioni non salvate: {e}");
        }
    }

    /// Asks Google which image models a key can use: a new key (saved only
    /// if it works) or, with `None`, the saved one. Free.
    fn check_sticker_key(&mut self, new: Option<String>) {
        let key = new.unwrap_or_else(|| self.settings.gemini_key.clone());
        if key.is_empty() {
            return;
        }
        let check = self.stickers.checking(&self.window);
        std::thread::spawn(move || {
            let models = stickers::gemini(&key).image_models();
            post(move |ui| {
                let saved = ui.settings.sticker_model.clone();
                let model = ui.stickers.checked(&ui.window, check, &key, &saved, models);
                if let Some(model) = model {
                    ui.settings.gemini_key = key;
                    ui.settings.sticker_model = model;
                    ui.save_settings();
                }
            });
        });
    }

    /// Has Nano Banana draw a sticker. This is the step that costs: it runs
    /// only when the person presses "Genera".
    fn draw_sticker(&mut self, subject: &str, style: usize) {
        let key = self.settings.gemini_key.clone();
        let subject = stickers::subject(subject);
        // One at a time: each one is paid for.
        if subject.is_empty() || self.stickers.is_drawing(&self.window) {
            return;
        }
        if key.is_empty() {
            self.toast("Manca la chiave di Google: aggiungila dall'ingranaggio degli adesivi");
            return;
        }
        let side = self.stickers.drawing(&self.window);
        let model = Stickers::model(&self.settings.sticker_model);
        std::thread::spawn(move || {
            let drawn = stickers::draw(&key, &model, &subject, style, side);
            post(move |ui| {
                if let Some(news) = ui.stickers.drawn(&ui.window, &subject, drawn) {
                    ui.toast(&news);
                }
            });
        });
    }

    /// Saves the sticker in the maker among mine, and sends it to the chat
    /// the maker was opened from when asked.
    fn keep_made_sticker(&mut self, send: bool) {
        match self.stickers.keep_made(&self.window) {
            Ok(id) => {
                let stk = self.window.global::<Stk>();
                stk.set_maker_open(false);
                if send {
                    self.send_sticker(stk.get_maker_pane(), &id);
                } else {
                    self.toast("Adesivo salvato tra i tuoi");
                }
            }
            // It stays in the maker, to try again.
            Err(e) => self.toast(&format!("Adesivo non salvato: {e}")),
        }
    }

    fn message_items(
        &self,
        chat: &str,
        messages: &[Message],
        read_by_last: u32,
    ) -> Vec<MessageItem> {
        let group = self
            .chats
            .iter()
            .find(|c| c.id == chat)
            .is_some_and(|c| c.kind != ChatKind::Direct);
        let members = self
            .chats
            .iter()
            .find(|c| c.id == chat)
            .map(|c| c.members.len().saturating_sub(1))
            .unwrap_or(1);
        let last_mine = messages.iter().rposition(|m| m.sender == self.me);
        let by_id: HashMap<&str, &Message> = messages
            .iter()
            .map(|m| (m.content.id.as_str(), m))
            .collect();
        // Bubbles by the same person within five minutes form a run.
        let bubble = |m: &Message| {
            !m.sender.is_empty()
                && matches!(
                    m.content.body,
                    Body::Text { .. }
                        | Body::File { .. }
                        | Body::Voice { .. }
                        | Body::Sticker { .. }
                        | Body::Poll { .. }
                        | Body::Unsupported
                )
        };
        let same_run = |a: &Message, b: &Message| {
            bubble(a) && bubble(b) && a.sender == b.sender && (b.at - a.at).abs() <= 5 * 60 * 1000
        };
        let mut out = Vec::with_capacity(messages.len());
        for (i, m) in messages.iter().enumerate() {
            let mine = m.sender == self.me;
            let system = m.sender.is_empty();
            let first = i == 0 || !same_run(&messages[i - 1], m);
            let last = messages.get(i + 1).is_none_or(|next| !same_run(m, next));
            let name = if mine {
                "Tu".to_string()
            } else {
                self.name_of(&m.sender)
            };
            let mut item = MessageItem {
                id: m.content.id.clone().into(),
                mine,
                sender: name.clone().into(),
                initials: initials(&name).into(),
                hue: hue(&m.sender),
                photo: if mine || system {
                    Image::default()
                } else {
                    self.photo(&m.sender)
                },
                first,
                last,
                time: clock(m.at).into(),
                edited: m.edited,
                deleted: m.deleted,
                ..Default::default()
            };
            if !m.reactions.is_empty() && !m.deleted {
                let chips: Vec<Reaction> = m
                    .reactions
                    .iter()
                    .map(|(emoji, who)| self.reaction(emoji, who))
                    .collect();
                item.reactions = ModelRc::new(VecModel::from(chips));
            }
            match &m.content.body {
                // Withdrawn: whatever it was, only "Messaggio eliminato".
                _ if m.deleted && !system => item.kind = 0,
                Body::Text {
                    text,
                    reply_to,
                    forwarded_from,
                    link,
                } => {
                    item.kind = if system { 4 } else { 0 };
                    item.text = text.clone().into();
                    item.forwarded = forwarded_from.clone().unwrap_or_default().into();
                    if !system && !m.deleted && !links::find(text).is_empty() {
                        item.has_links = true;
                        item.rich = slint::StyledText::from_markdown(&links::markdown(text))
                            .unwrap_or_else(|_| slint::StyledText::from_plain_text(text));
                    }
                    if let Some(l) = link.as_ref().filter(|_| !system && !m.deleted) {
                        self.fill_link(&mut item, l);
                    }
                    // Only emoji, on its own: shown large.
                    if !system && !m.deleted && reply_to.is_none() && forwarded_from.is_none() {
                        item.jumbo = crate::emoji::jumbo_size(text);
                    }
                    if let Some(r) = reply_to.as_deref().and_then(|id| by_id.get(id)) {
                        let who = if r.sender == self.me {
                            "Tu".into()
                        } else {
                            self.name_of(&r.sender)
                        };
                        let what = if r.deleted {
                            "Messaggio eliminato".to_string()
                        } else {
                            r.content.preview()
                        };
                        item.reply = format!("{who}: {what}").into();
                    }
                }
                Body::File {
                    file,
                    caption,
                    forwarded_from,
                } => {
                    item.kind = 1;
                    item.text = caption.clone().into();
                    item.forwarded = forwarded_from.clone().unwrap_or_default().into();
                    fill_file(&mut item, file);
                    self.fill_media(&mut item, file);
                    self.fill_save(&mut item, file);
                }
                Body::Voice {
                    file,
                    duration_ms,
                    waveform,
                } => {
                    item.kind = 2;
                    fill_file(&mut item, file);
                    item.duration = voice::mmss(*duration_ms).into();
                    item.waveform = ModelRc::from(Rc::new(VecModel::from(voice::bars(
                        waveform,
                        &m.content.id,
                    ))));
                }
                Body::Sticker { file, label } => {
                    item.kind = 8;
                    item.text = stickers::label(label).into();
                    item.sticker = self.stickers.picture(&file.blob).unwrap_or_default();
                }
                Body::Poll {
                    question,
                    options,
                    multiple,
                } => {
                    item.kind = 3;
                    item.text = question.clone().into();
                    let tally = m.tally.clone().unwrap_or_default();
                    let lead = tally.counts.iter().copied().max().unwrap_or(0);
                    let opts: Vec<PollOption> = options
                        .iter()
                        .enumerate()
                        .map(|(i, label)| {
                            let votes = tally.counts.get(i).copied().unwrap_or(0);
                            PollOption {
                                label: label.clone().into(),
                                votes: votes as i32,
                                fraction: if tally.voters == 0 {
                                    0.0
                                } else {
                                    votes as f32 / tally.voters as f32
                                },
                                mine: tally.mine.contains(&(i as u16)),
                                leader: lead > 0 && votes == lead,
                            }
                        })
                        .collect();
                    item.poll_options = ModelRc::new(VecModel::from(opts));
                    // The results show only once I have voted.
                    let revealed = !tally.mine.is_empty();
                    item.poll_revealed = revealed;
                    item.poll_kind = if *multiple {
                        "SONDAGGIO · PIÙ RISPOSTE"
                    } else {
                        "SONDAGGIO · UNA RISPOSTA"
                    }
                    .into();
                    let faces: Vec<PollVoter> = tally
                        .who
                        .iter()
                        .take(6)
                        .map(|id| {
                            let name = if *id == self.me {
                                "Tu".to_string()
                            } else {
                                self.name_of(id)
                            };
                            PollVoter {
                                initials: initials(&name).into(),
                                hue: hue(id),
                            }
                        })
                        .collect();
                    item.poll_voters = ModelRc::new(VecModel::from(faces));
                    item.poll_info = if !revealed {
                        "Vota per vedere i risultati".to_string()
                    } else {
                        match tally.voters {
                            1 => "1 persona ha votato · clicca per cambiare".to_string(),
                            n => format!("{n} persone hanno votato · clicca per cambiare"),
                        }
                    }
                    .into();
                }
                Body::Trillo => {
                    item.kind = 5;
                    item.text = if mine {
                        "Hai mandato un trillo".into()
                    } else {
                        format!("{name} ti ha mandato un trillo").into()
                    };
                }
                Body::Call { video } => {
                    item.kind = 6;
                    item.video = *video;
                    let b = self.bubble_of(chat, &m.content.id, m.at, *video);
                    item.call_live = b.live;
                    item.call_missed = b.missed;
                    item.call_title = b.title.into();
                    item.call_sub = b.sub.into();
                    let what = if *video {
                        "una videochiamata"
                    } else {
                        "una chiamata"
                    };
                    item.text = if mine {
                        format!("Hai avviato {what}")
                    } else {
                        format!("{name} ha avviato {what}")
                    }
                    .into();
                }
                Body::Event(info) => {
                    item.kind = 7;
                    item.hue = hue(chat);
                    item.text = info.title.clone().into();
                    item.file_info = info.notes.clone().into();
                    item.event_online = info.online;
                    match &m.event {
                        Some(e) => {
                            item.event_when = calendar::bubble_when(&e.info).into();
                            item.text = e.info.title.clone().into();
                            item.file_info = e.info.notes.clone().into();
                            item.event_online = e.info.online;
                            item.event_answer = calendar::answer_code(e.answer_of(&self.me));
                            if !e.cancelled {
                                item.event_counts = calendar::counts(e).into();
                            }
                            item.event_cancelled = e.cancelled;
                            item.event_joinable = calendar::joinable(
                                &e.info,
                                chrono::Local::now().timestamp_millis(),
                            ) && !e.cancelled;
                        }
                        None => item.event_when = calendar::bubble_when(info).into(),
                    }
                    item.sender = if mine {
                        "Organizzata da te".into()
                    } else {
                        format!("Organizzata da {name}").into()
                    };
                }
                Body::ChatMeta { title, .. } => {
                    item.kind = 4;
                    item.text = if mine {
                        format!("Hai chiamato il gruppo «{title}»")
                    } else {
                        format!("{name} ha chiamato il gruppo «{title}»")
                    }
                    .into();
                }
                _ => {
                    item.kind = 0;
                    item.text = "Messaggio non supportato da questa versione di Trillo".into();
                }
            }
            let bubble_kind = item.kind < 4 || item.kind == 8;
            if Some(i) == last_mine && bubble_kind && read_by_last > 0 {
                item.status = if !group || members <= 1 {
                    "Letto".into()
                } else if read_by_last as usize >= members {
                    "Letto da tutti".into()
                } else {
                    format!("Letto da {read_by_last}").into()
                };
            }
            let live = !m.deleted && !system;
            item.forwardable = live
                && matches!(
                    m.content.body,
                    Body::Text { .. }
                        | Body::File { .. }
                        | Body::Voice { .. }
                        | Body::Sticker { .. }
                );
            // A file is copied by "Copia"; its text is only the caption.
            item.copyable = live
                && match &m.content.body {
                    Body::Text { .. } => true,
                    Body::File { caption, .. } => !caption.is_empty(),
                    _ => false,
                };
            item.editable = live
                && mine
                && matches!(
                    m.content.body,
                    Body::Text {
                        forwarded_from: None,
                        ..
                    }
                );
            out.push(item);
        }
        out
    }

    /// One emoji under a message: how many put it and who, me first.
    fn reaction(&self, emoji: &str, who: &[String]) -> Reaction {
        let mine = who.contains(&self.me);
        let mut names: Vec<String> = who
            .iter()
            .filter(|id| **id != self.me)
            .map(|id| self.name_of(id))
            .collect();
        if mine {
            names.insert(0, "Tu".into());
        }
        Reaction {
            emoji: emoji.into(),
            count: who.len() as i32,
            mine,
            who: list_of(&names).into(),
        }
    }

    // ---- the choice of widgets ---------------------------------------------

    fn widget_list(&self) -> Vec<i32> {
        self.widget_order.iter().collect()
    }

    /// Saves the chosen widgets and offers the others under "Aggiungi".
    fn widgets_chosen(&mut self) {
        let order = self.widget_list();
        self.window
            .set_widget_hidden(ModelRc::new(VecModel::from(crate::widgets::hidden(&order))));
        self.settings.widgets = crate::widgets::names(&order);
        self.save_settings();
    }

    /// Fades the widget out, then takes it away.
    fn widget_remove(&mut self, w: i32) {
        self.window.set_widget_leaving(w);
        self.widget_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(260),
            move || {
                with_ui(|ui| {
                    if let Some(at) = ui.widget_list().iter().position(|&x| x == w) {
                        ui.widget_order.remove(at);
                        if at < ui.widget_heights.len() {
                            ui.widget_heights.remove(at);
                        }
                    }
                    ui.window.set_widget_leaving(-1);
                    ui.widgets_chosen();
                });
            },
        );
    }

    fn widget_add(&mut self, w: i32) {
        if !self.widget_list().contains(&w) {
            self.widget_order.push(w);
            self.widgets_chosen();
        }
    }

    fn widget_drop(&mut self, from: usize, dy: f32) {
        let order = self.widget_list();
        let mut heights = self.widget_heights.clone();
        heights.resize(order.len(), 0.0);
        let to = crate::widgets::drop_target(&heights, from, dy);
        if to == from || from >= order.len() {
            return;
        }
        let w = self.widget_order.remove(from);
        self.widget_order.insert(to, w);
        let h = heights.remove(from);
        heights.insert(to, h);
        self.widget_heights = heights;
        self.widgets_chosen();
    }

    /// Who is available now, for the "Il team adesso" widget.
    fn refresh_team_now(&self) {
        let mut others: Vec<&User> = self.users.values().filter(|u| u.id != self.me).collect();
        others.sort_by_key(|u| u.name.to_lowercase());
        let available: Vec<&User> = others
            .iter()
            .copied()
            .filter(|u| presence_dot(u.presence) == 1)
            .collect();
        let title = match (others.len(), available.len()) {
            (0, _) => "Ancora nessun collega".to_string(),
            (_, 0) => "Nessuno disponibile".to_string(),
            (n, 1) => format!("1 disponibile su {n}"),
            (n, a) => format!("{a} disponibili su {n}"),
        };
        // The others who said where they are (offline people are not named).
        let line = others
            .iter()
            .filter(|u| !matches!(presence_dot(u.presence), 0 | 1))
            .take(3)
            .map(|u| {
                let first = u.name.split_whitespace().next().unwrap_or(&u.name);
                format!("{first} {}", presence_label(u.presence))
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let faces: Vec<Colleague> = available
            .iter()
            .take(6)
            .map(|u| Colleague {
                id: u.id.clone().into(),
                name: u.name.clone().into(),
                initials: initials(&u.name).into(),
                hue: hue(&u.id),
                photo: self.photo(&u.id),
                presence: presence_dot(u.presence),
                status: u.status.clone().into(),
                selected: false,
            })
            .collect();
        self.window.set_team_now_title(title.into());
        self.window.set_team_now_line(line.into());
        self.window
            .set_team_now_faces(ModelRc::new(VecModel::from(faces)));
    }

    /// Latest poll and files of the focused chat, for the widgets column.
    fn refresh_widgets(&self) {
        let focused = self.window.get_focused_pane().max(0) as usize;
        let Some(p) = self.panes.get(focused) else {
            self.window.set_has_widget_poll(false);
            self.window.set_widget_files(ModelRc::default());
            self.window.set_widget_links(ModelRc::default());
            return;
        };
        let poll = (0..p.model.row_count())
            .rev()
            .filter_map(|i| p.model.row_data(i))
            .find(|m| m.kind == 3);
        self.window.set_has_widget_poll(poll.is_some());
        if let Some(poll) = poll {
            self.window.set_widget_poll(poll);
        }
        let files: Vec<WidgetFile> = p
            .raw
            .iter()
            .rev()
            .filter(|m| !m.deleted)
            .filter_map(|m| match &m.content.body {
                Body::File { file, .. } => Some(WidgetFile {
                    message_id: m.content.id.clone().into(),
                    name: file.name.clone().into(),
                    info: format!(
                        "{} · {}",
                        if m.sender == self.me {
                            "Tu".into()
                        } else {
                            self.name_of(&m.sender)
                        },
                        short_time(m.at)
                    )
                    .into(),
                    ext: extension(&file.name).into(),
                }),
                _ => None,
            })
            .take(3)
            .collect();
        self.window
            .set_widget_files(ModelRc::new(VecModel::from(files)));
        // The last links sent, each once.
        let mut seen = HashSet::new();
        let found: Vec<WidgetLink> = p
            .raw
            .iter()
            .rev()
            .filter(|m| !m.deleted)
            .filter_map(|m| match &m.content.body {
                Body::Text { text, link, .. } => {
                    let url = link
                        .as_ref()
                        .map(|l| l.url.clone())
                        .or_else(|| links::first(text))?;
                    Some((m, url, link.as_ref()))
                }
                _ => None,
            })
            .filter(|(_, url, _)| seen.insert(url.clone()))
            .take(3)
            .map(|(m, url, link)| {
                let site = links::domain(&url);
                let title = link
                    .map(|l| l.title.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| site.clone());
                let who = if m.sender == self.me {
                    "Tu".to_string()
                } else {
                    self.name_of(&m.sender)
                };
                WidgetLink {
                    letter: site
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_default()
                        .into(),
                    info: format!("{site} · {who}").into(),
                    title: title.into(),
                    url: url.into(),
                }
            })
            .collect();
        self.window
            .set_widget_links(ModelRc::new(VecModel::from(found)));
    }
}

/// Asks for a program to open files with.
fn pick_program() -> Option<std::path::PathBuf> {
    let dialog = rfd::FileDialog::new().set_title("Scegli il programma");
    let dialog = if cfg!(windows) {
        dialog.add_filter("Programmi", &["exe"]).set_directory(
            std::env::var_os("ProgramFiles")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
        )
    } else if cfg!(target_os = "macos") {
        dialog.set_directory("/Applications")
    } else {
        dialog.set_directory("/usr/bin")
    };
    dialog.pick_file()
}

/// Asks where to save a shared file, then downloads it.
fn save_dialog(file: FileRef) {
    std::thread::spawn(move || {
        let dir = dirs::download_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        if let Some(to) = rfd::FileDialog::new()
            .set_title("Salva il file")
            .set_directory(dir)
            .set_file_name(&file.name)
            .save_file()
        {
            let _ = slint::invoke_from_event_loop(move || command(Command::SaveFile { file, to }));
        }
    });
}

fn fill_file(item: &mut MessageItem, file: &FileRef) {
    item.file_name = file.name.clone().into();
    item.file_info = format!("{} · cifrato", human_size(file.size)).into();
    item.file_ext = extension(&file.name).into();
}

/// "Anna", "Anna e Luca", "Anna, Luca e Sara".
fn list_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} e {last}", first.join(", ")),
    }
}

/// Replaces the rows that changed and appends new ones, so that existing
/// bubbles keep their state and only new ones play the entry animation.
fn sync_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    sync_model_by(model, rows, |a, b| a == b);
}

fn sync_model_by<T: Clone + 'static>(
    model: &VecModel<T>,
    rows: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
) {
    let old = model.row_count();
    let keep = old.min(rows.len());
    for (i, row) in rows.iter().enumerate().take(keep) {
        if !model.row_data(i).is_some_and(|shown| same(&shown, row)) {
            model.set_row_data(i, row.clone());
        }
    }
    if rows.len() > old {
        for row in rows.into_iter().skip(old) {
            model.push(row);
        }
    } else {
        for i in (rows.len()..old).rev() {
            model.remove(i);
        }
    }
}

/// Whether two message rows show the same. The lists inside a row
/// (reactions, poll options, sound bars) are new objects at every refresh
/// and Slint compares them by identity: here they count by what they hold,
/// so a bubble is redrawn only when something in it changed.
fn same_message(shown: &MessageItem, new: &MessageItem) -> bool {
    fn same_rows<T: PartialEq + 'static>(a: &ModelRc<T>, b: &ModelRc<T>) -> bool {
        a.row_count() == b.row_count() && a.iter().zip(b.iter()).all(|(x, y)| x == y)
    }
    let mut new = new.clone();
    if same_rows(&shown.reactions, &new.reactions) {
        new.reactions = shown.reactions.clone();
    }
    // A vote changes the options in place, so the bars grow from where
    // they were instead of being drawn anew.
    if shown.poll_options.row_count() == new.poll_options.row_count() {
        for (i, row) in new.poll_options.iter().enumerate() {
            if shown.poll_options.row_data(i).as_ref() != Some(&row) {
                shown.poll_options.set_row_data(i, row);
            }
        }
        new.poll_options = shown.poll_options.clone();
    }
    if same_rows(&shown.poll_voters, &new.poll_voters) {
        new.poll_voters = shown.poll_voters.clone();
    }
    if same_rows(&shown.waveform, &new.waveform) {
        new.waveform = shown.waveform.clone();
    }
    *shown == new
}

pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    let take = |w: &str| {
        w.chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_default()
    };
    match words.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect::<String>().to_uppercase(),
        [first, .., last] => format!("{}{}", take(first), take(last)),
    }
}

/// A stable colour index (0-5) for a person or chat.
/// The capital letter that stands for a site: "T" for trillo.app.
fn letter_of(domain: &str) -> String {
    domain
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "·".into())
}

pub fn hue(id: &str) -> i32 {
    let h = id
        .bytes()
        .fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    (h % 6) as i32
}

/// The dot under an avatar: 0 offline, 1 available, 2 busy, 3 do not
/// disturb, 4 away.
fn presence_dot(p: Presence) -> i32 {
    match p {
        Presence::Automatic | Presence::Available => 1,
        Presence::Busy => 2,
        Presence::DoNotDisturb => 3,
        Presence::Away => 4,
        Presence::Invisible => 0,
    }
}

fn presence_label(p: Presence) -> &'static str {
    match p {
        Presence::Automatic | Presence::Available => "disponibile",
        Presence::Busy => "occupato",
        Presence::DoNotDisturb => "non disturbare",
        Presence::Away => "assente",
        Presence::Invisible => "offline",
    }
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn local(ms: i64) -> chrono::DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now)
}

/// "09:41" for today, "Ieri", the weekday within a week, otherwise the date.
pub fn short_time(ms: i64) -> String {
    let t = local(ms);
    let today = Local::now().date_naive();
    let days = (today - t.date_naive()).num_days();
    match days {
        0 => t.format("%H:%M").to_string(),
        1 => "Ieri".into(),
        2..=6 => ["Lun", "Mar", "Mer", "Gio", "Ven", "Sab", "Dom"]
            [t.weekday().num_days_from_monday() as usize]
            .into(),
        _ => t.format("%d/%m/%y").to_string(),
    }
}

/// "Mattia" for "Mattia Patruno".
fn first_name(name: &str) -> String {
    name.split_whitespace().next().unwrap_or(name).to_string()
}

fn clock(ms: i64) -> String {
    let t = local(ms);
    if t.date_naive() == Local::now().date_naive() {
        t.format("%H:%M").to_string()
    } else {
        format!("{} {}", short_time(ms), t.format("%H:%M"))
    }
}

pub fn human_size(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{} KB", b / 1024),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)).replace('.', ","),
    }
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.chars().take(4).collect::<String>().to_uppercase())
        .unwrap_or_else(|| "FILE".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_and_sizes() {
        assert_eq!(initials("Luca Moretti"), "LM");
        assert_eq!(initials("Team Prodotto Due"), "TD");
        assert_eq!(initials("anna"), "AN");
        assert_eq!(initials(""), "?");
        assert_eq!(human_size(1_250_000), "1,2 MB");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(extension("Roadmap_Q1.xlsx"), "XLSX");
    }

    #[test]
    fn hue_is_stable_and_bounded() {
        assert_eq!(hue("u_1"), hue("u_1"));
        assert!((0..6).contains(&hue("whatever")));
    }

    #[test]
    fn names_are_listed_the_italian_way() {
        let n = |names: &[&str]| list_of(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(n(&[]), "");
        assert_eq!(n(&["Tu"]), "Tu");
        assert_eq!(n(&["Tu", "Anna"]), "Tu e Anna");
        assert_eq!(n(&["Tu", "Anna", "Luca"]), "Tu, Anna e Luca");
    }

    #[test]
    fn message_rows_compare_by_what_they_show() {
        let row = |emoji: &str, count: i32| MessageItem {
            id: "m1".into(),
            text: "ciao".into(),
            reactions: ModelRc::new(VecModel::from(vec![Reaction {
                emoji: emoji.into(),
                count,
                mine: true,
                who: "Tu".into(),
            }])),
            ..Default::default()
        };
        assert!(same_message(&row("👍", 1), &row("👍", 1)));
        assert!(!same_message(&row("👍", 1), &row("👍", 2)));
        assert!(!same_message(&row("👍", 1), &row("❤️", 1)));
        assert!(!same_message(&row("👍", 1), &MessageItem::default()));
        let mut edited = row("👍", 1);
        edited.text = "ciao!".into();
        assert!(!same_message(&row("👍", 1), &edited));
    }

    #[test]
    fn model_sync_appends_and_updates() {
        let m = VecModel::from(vec![1, 2, 3]);
        sync_model(&m, vec![1, 5, 3, 4]);
        assert_eq!(m.iter().collect::<Vec<_>>(), vec![1, 5, 3, 4]);
        sync_model(&m, vec![1]);
        assert_eq!(m.iter().collect::<Vec<_>>(), vec![1]);
    }
}

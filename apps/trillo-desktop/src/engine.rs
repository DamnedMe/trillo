//! The chat engine thread: owns the [`Client`] (network, MLS, archive) so the
//! window never waits on it.
//!
//! The window sends [`Command`]s; the engine answers with [`Event`]s through a
//! callback that runs on the engine thread (the UI side hops to the event
//! loop with `slint::invoke_from_event_loop`).
//!
//! After every command and every sync the engine re-sends the chat list and
//! the messages of the chats on screen: reading them from SQLite takes
//! microseconds, and the UI keeps only what changed.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use trillo_core::calendar::CalendarEvent;
use trillo_core::client::{Client, LinkOffer, LinkProgress, Update};
use trillo_core::content::{Body, EventInfo, Rsvp};
use trillo_core::live::{Live, Signal};
use trillo_core::store::{ChatSummary, Message, User};
use trillo_protocol::{
    Presence,
    api::{ChatKind, DeviceInfo},
};

/// Messages kept on screen per chat (older ones load on demand).
const PAGE: u32 = 120;

/// The preview that goes with a text.
#[derive(Debug)]
pub enum LinkJob {
    Ready(crate::links::Fetched),
    Fetch(String),
}

/// Where the words read from a file go: its blob, and the words (`Ok(None)`
/// when there were none to read, `Err` when it could not be downloaded).
pub struct TextSink(pub Box<dyn Fn(String, TextRead) + Send>);

/// The words of one file: `Ok(None)` none to read, `Err` not downloaded.
pub type TextRead = Result<Option<String>, ()>;

impl std::fmt::Debug for TextSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TextSink")
    }
}

/// Work of the agents' server; `writes` when it may change chats.
pub struct AgentJob {
    pub job: trillo_mcp::Job,
    pub writes: bool,
}

impl std::fmt::Debug for AgentJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AgentJob {{ writes: {} }}", self.writes)
    }
}

/// What the window asks for.
#[derive(Debug)]
pub enum Command {
    /// The folder of the monthly backup of files (`None`: no backup).
    Backup(Option<PathBuf>),
    /// The key of the chats' backup, from the password chosen (`None`:
    /// the chats are not backed up). A new key writes a backup at once.
    ChatKey(Option<trillo_core::chat_backup::BackupKey>),
    /// A backup of the chats was written (the month it counts for), or why not.
    ChatBackedUp(Result<String, String>),
    /// Brings back, from a backup file, the chats this archive lacks.
    RestoreChats(PathBuf),
    /// A round of background downloads ended (see [`Engine::keep_files`]):
    /// the files gone from the server, and whether more wait.
    FilesKept {
        gone: Vec<String>,
        more: bool,
    },
    /// The set of chats on screen changed (up to four side by side).
    Show(Vec<String>),
    /// Mark a chat read (it is on screen and the window has focus).
    MarkRead(String),
    Send {
        chat: String,
        body: Body,
    },
    /// A text with the preview of its first link: read already while it
    /// was typed, or to be read now (a few seconds at most).
    SendLinked {
        chat: String,
        body: Body,
        link: LinkJob,
    },
    SendFile {
        chat: String,
        path: PathBuf,
        caption: String,
    },
    /// A file that is not on the disk (a pasted picture).
    SendBytes {
        chat: String,
        name: String,
        bytes: Vec<u8>,
        caption: String,
    },
    /// A recorded voice message, already encoded.
    SendVoice {
        chat: String,
        data: Vec<u8>,
        duration_ms: u32,
        waveform: Vec<u8>,
    },
    /// Downloads a voice message to play it (answered with [`Event::Voice`]).
    LoadVoice(trillo_core::content::FileRef),
    /// One of my stickers. The first time its file is uploaded (answered
    /// with [`Event::StickerSent`]); from then on `known` says where it
    /// already is, and only the message travels.
    SendSticker {
        chat: String,
        /// Its id in my collection.
        sticker: String,
        png: Vec<u8>,
        known: Option<trillo_core::content::FileRef>,
        label: String,
    },
    /// Downloads a sticker someone sent (answered with [`Event::Sticker`]).
    LoadSticker(trillo_core::content::FileRef),
    /// Downloads a photo of a chat (answered with [`Event::ChatPhoto`]).
    LoadChatPhoto(trillo_core::content::FileRef),
    /// Downloads a document to read it (answered with [`Event::Document`]).
    LoadDocument(trillo_core::content::FileRef),
    /// Downloads a document, writes it to `path` and hands it to another
    /// program (see `opener.rs`).
    OpenOutside {
        file: trillo_core::content::FileRef,
        path: PathBuf,
        opener: crate::opener::Opener,
    },
    /// Downloads a file, writes it where [`crate::opener::clip_path`] says
    /// and puts it on the clipboard, as if copied from a folder.
    CopyFile(trillo_core::content::FileRef),
    /// Downloads a file dragged out of a chat to where
    /// [`crate::opener::clip_path`] says, and answers with that path.
    PrepareDrag {
        file: trillo_core::content::FileRef,
        reply: std::sync::mpsc::Sender<Result<PathBuf, String>>,
    },
    /// Downloads a video and writes its decrypted copy for the player
    /// (answered by [`Event::Video`]).
    PlayVideo(trillo_core::content::FileRef),
    /// Every file shared in a chat (answered with [`Event::Files`]).
    Files(String),
    /// Downloads files and reads the words inside them, away from the
    /// engine thread; each result goes to `done`, one by one.
    ReadTexts {
        files: Vec<trillo_core::content::FileRef>,
        done: TextSink,
    },
    /// The screen of `chat` reaches back to message `seq` (a file found
    /// by the search, to show where it was sent).
    Reach {
        chat: String,
        seq: u64,
    },
    /// Downloads a file straight into the Download folder, under a name
    /// no other file there has; answered with [`Event::Downloaded`].
    Download(trillo_core::content::FileRef),
    /// Writes a downloaded file to `to`.
    SaveFile {
        file: trillo_core::content::FileRef,
        to: PathBuf,
    },
    OpenDirect(String),
    CreateGroup {
        title: String,
        members: Vec<String>,
    },
    AddMembers {
        chat: String,
        members: Vec<String>,
    },
    RemoveMembers {
        chat: String,
        members: Vec<String>,
    },
    SetPresence {
        presence: Presence,
        status: Option<String>,
    },
    /// Changes my name for the whole team.
    SetName(String),
    /// Sets my profile photo from a picture on disk, or takes it away.
    SetPhoto(Option<std::path::PathBuf>),
    /// Downloads a colleague's profile photo (answered with [`Event::Photo`]).
    LoadPhoto(String),
    SetPinned {
        chat: String,
        pinned: bool,
    },
    SetMuted {
        chat: String,
        muted: bool,
    },
    SetArchived {
        chat: String,
        archived: bool,
    },
    /// "Elimina per me": a group still going is left, any other chat is
    /// emptied and hidden on all my devices.
    DeleteForMe(String),
    /// Deletes a group I created for everyone.
    DeleteForEveryone(String),
    /// "Elimina per me" on one message: gone here and on my other devices.
    HideMessage {
        chat: String,
        id: String,
    },
    /// Join the call of a chat (answered with [`Event::CallReady`]); with
    /// `announce`, the chat is told that a call started.
    JoinCall {
        chat: String,
        video: bool,
        announce: bool,
    },
    /// I left the call of a chat: told to the chat, for the call history.
    CallLeft {
        chat: String,
        joined_ms: i64,
        left_ms: i64,
        /// The message that announced the call, when known.
        call: Option<String>,
    },
    /// What this device received in a call (see `trillo_media::CallEvent::Traffic`).
    CallTraffic {
        bytes: u64,
        seconds: u64,
    },
    /// The days the calendar needs (answered with [`Event::Calendar`],
    /// again after every change).
    Calendar {
        from_ms: i64,
        to_ms: i64,
    },
    PlanEvent {
        chat: String,
        info: EventInfo,
    },
    MoveEvent {
        chat: String,
        event: String,
        info: EventInfo,
    },
    CancelEvent {
        chat: String,
        event: String,
    },
    AnswerEvent {
        chat: String,
        event: String,
        answer: Rsvp,
    },
    /// The devices of the account (answered with [`Event::Devices`]).
    Devices,
    /// Signs another device of the account out for good.
    RemoveDevice(String),
    /// Opens a request to link a phone (answered with [`Event::Link`]).
    LinkStart,
    /// Looks how the request is going; the window asks every second while
    /// its dialog is open (answered with [`Event::Link`] when it moved).
    LinkTick,
    /// The person's answer to the phone that read the code.
    LinkAnswer(bool),
    /// The dialog was closed: a request still open is given up.
    LinkStop,
    Sync,
    /// Work of the agents' server (trillo-mcp) with the client.
    Agent(AgentJob),
    /// Where automatic updates stand (from the updater's own thread).
    UpdateStatus(crate::update::Status),
    Quit,
}

/// What the engine reports.
#[derive(Debug, Clone)]
pub enum Event {
    /// Signed in: my user id.
    Ready {
        me: String,
    },
    /// Every file of a chat, newest first (see [`Command::Files`]).
    Files {
        chat: String,
        messages: Vec<Message>,
    },
    /// Could not start (bad team code, server unreachable…).
    Failed(String),
    /// The live connection came up or dropped.
    Online(bool),
    Users(Vec<User>),
    Chats(Vec<ChatSummary>),
    /// The messages of a chat on screen, oldest first, with how many other
    /// members read my last message.
    Messages {
        chat: String,
        messages: Vec<Message>,
        read_by_last: u32,
    },
    /// A new message from a colleague (for notifications).
    Incoming {
        chat: String,
        from: String,
        preview: String,
        /// The message announces a call (video or not).
        call: Option<bool>,
    },
    /// A colleague sent a trillo.
    Trillo {
        chat: String,
        from: String,
    },
    /// A chat to put on screen (just created or opened).
    Open(String),
    /// Everything to join the call of a chat.
    CallReady {
        chat: String,
        video: bool,
        ticket: trillo_core::client::CallTicket,
        /// The message that announced it, when this computer did.
        call: Option<String>,
    },
    /// The call history, newest first (again after every change).
    Calls(Vec<trillo_core::store::CallRecord>),
    /// A voice message, downloaded and decrypted (still encoded).
    Voice {
        blob: String,
        data: Vec<u8>,
    },
    /// Where the file of one of my stickers is on the server, to send it
    /// again without uploading it.
    StickerSent {
        sticker: String,
        file: trillo_core::content::FileRef,
    },
    /// A sticker someone sent, downloaded and decrypted; `None` when it
    /// could not be had (the row then stays a placeholder).
    Sticker {
        blob: String,
        png: Option<Vec<u8>>,
    },
    /// A photo of a chat, downloaded and decrypted (or just sent from
    /// here); `None` when it could not be had.
    ChatPhoto {
        blob: String,
        bytes: Option<Vec<u8>>,
    },
    /// The chats were saved in the backup folder (the day, as shown).
    ChatBackup(String),
    /// A file downloaded into the Download folder: where it went, or why not.
    Downloaded {
        blob: String,
        saved: Result<PathBuf, String>,
    },
    /// A video ready to play: where its decrypted copy is, or why not.
    Video {
        blob: String,
        path: Result<PathBuf, String>,
    },
    /// A document to read, downloaded and decrypted; `None` when it could
    /// not be had.
    Document {
        blob: String,
        bytes: Option<Vec<u8>>,
    },
    /// A profile photo, ready for the screen; `None` when it could not be
    /// had (the initials stay).
    Photo {
        avatar: String,
        pixels: Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
    },
    /// The events of the days asked for, and my own next ones (for the
    /// "next meeting" widget and the reminders).
    Calendar {
        events: Vec<CalendarEvent>,
        upcoming: Vec<CalendarEvent>,
    },
    /// The devices of the account.
    Devices(Vec<DeviceInfo>),
    /// Where the link of a phone stands.
    Link(LinkStep),
    /// Something went wrong; a short sentence for the user.
    Error(String),
    /// Something worked; a short sentence for the user.
    Notice(String),
    /// Where automatic updates stand; `Ready` once a newer Trillo is
    /// downloaded and checked.
    UpdateStatus(crate::update::Status),
}

/// The steps of linking a phone, as the window shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkStep {
    /// The address to put in the QR code, and when it stops being good
    /// (milliseconds since 1970).
    Code { address: String, expires_at: i64 },
    /// A phone read the code: it shows these same digits. The phone is
    /// let in at once (Damian's choice, 2026-12-14): reading the QR from
    /// this screen is the proof, and the linked phone can be unlinked from
    /// the dialog that shows it.
    Asked { code: String, device_name: String },
    /// Let in: the chats so far are being handed to the phone.
    Sending,
    Done {
        /// The device the phone became, to unlink it.
        device: String,
        device_name: String,
        chats: u32,
        messages: u32,
    },
    /// Over without a phone linked: why, in words.
    Ended(String),
}

/// A request to link a phone, while its dialog is open.
struct Linking {
    offer: LinkOffer,
    /// The phone that read the code, once it has.
    device_name: Option<String>,
    /// The device the phone became, and since when it is awaited.
    phone: Option<(String, Instant)>,
}

/// How long the phone may take, after the yes, to come in with its keys.
const PHONE_PATIENCE: Duration = Duration::from_secs(90);

/// How to get an account.
pub struct Start {
    pub data_dir: PathBuf,
    pub server: String,
    pub team_secret: String,
    pub name: String,
    pub device_name: String,
    /// The agents' server, told of news after every change.
    pub agent: Option<std::sync::Arc<trillo_mcp::Hub>>,
    /// The folder of the monthly backup of files, if one was chosen.
    pub backup: Option<PathBuf>,
    /// The key of the chats' backup, if a password was chosen.
    pub chat_key: Option<trillo_core::chat_backup::BackupKey>,
}

/// Files downloaded in the background per round.
const KEEP_BATCH: usize = 25;
/// How often the backup folder is brought up to date, at most.
const BACKUP_EVERY: Duration = Duration::from_secs(3600);

/// Starts the engine. `emit` is called on the engine thread.
pub fn spawn(start: Start, emit: impl Fn(Event) + Send + 'static) -> Sender<Command> {
    let (tx, rx) = mpsc::channel();
    let live_tx = tx.clone();
    std::thread::Builder::new()
        .name("trillo-engine".into())
        .spawn(move || run(start, rx, live_tx, &emit))
        .expect("the engine thread starts");
    tx
}

fn run(start: Start, rx: Receiver<Command>, tx: Sender<Command>, emit: &dyn Fn(Event)) {
    let opened = match Client::open(&start.data_dir) {
        Ok(Some(c)) if c.account().server == start.server.trim_end_matches('/') => Ok(c),
        Ok(Some(_)) => Err("questo computer è registrato su un altro server: \
                            cambia l'indirizzo nelle impostazioni o rimuovi l'archivio"
            .to_string()),
        Ok(None) => Client::register(
            &start.data_dir,
            &start.server,
            &start.team_secret,
            &start.name,
            &start.device_name,
        )
        .map_err(|e| match e {
            trillo_core::client::ClientError::Api(a) if a.status() == Some(401) => {
                "codice del team errato".to_string()
            }
            other => other.to_string(),
        }),
        Err(e) => Err(e.to_string()),
    };
    let mut client = match opened {
        Ok(c) => c,
        Err(e) => {
            emit(Event::Failed(e));
            return;
        }
    };
    emit(Event::Ready {
        me: client.me().to_string(),
    });

    // Releases are checked with this device's account, on their own thread.
    let update_tx = tx.clone();
    crate::update::start(client.api().clone(), move |status| {
        let _ = update_tx.send(Command::UpdateStatus(status));
    });

    // Every file sent or received is kept here too: the server lets it
    // go once the computers of the chat have it.
    match trillo_core::files::Keep::new(start.data_dir.join("file")) {
        Ok(keep) => {
            keep.set_backup(start.backup.clone());
            if let Err(e) = client.keep_files(keep) {
                tracing::warn!("copia dei file non attivata: {e}");
            }
        }
        Err(e) => tracing::warn!("cartella dei file non creata: {e}"),
    }
    let files_tx = tx.clone();

    let _live = Live::start(
        client.api().socket_url(),
        client.account().token.clone(),
        move |signal| {
            if signal != Signal::Disconnected {
                let _ = tx.send(Command::Sync);
            }
        },
    );

    let mut engine = Engine {
        client: &mut client,
        emit,
        shown: vec![],
        depth: std::collections::HashMap::new(),
        online: false,
        link: None,
        calendar: {
            let now = now_ms();
            (now - 7 * DAY_MS, now + 42 * DAY_MS)
        },
        calls: true,
        agent: start.agent.clone(),
        files_tx,
        keeping: false,
        backed_up: None,
        chat_key: start.chat_key.clone(),
    };
    // Start from the local archive, then catch up.
    if let Err(e) = engine.client.refresh_users() {
        tracing::warn!("rubrica non aggiornata: {e}");
    }
    let _ = engine.client.refresh_key_packages();
    engine.publish(true);
    engine.sync();
    engine.team();
    engine.keep_files();

    while let Ok(cmd) = rx.recv() {
        if matches!(cmd, Command::Quit) {
            break;
        }
        // Collapse a burst of syncs into one.
        if matches!(cmd, Command::Sync) {
            let mut pending = vec![];
            while let Ok(next) = rx.try_recv() {
                if !matches!(next, Command::Sync) {
                    pending.push(next);
                }
            }
            engine.sync();
            for c in pending {
                engine.handle(c);
            }
            continue;
        }
        engine.handle(cmd);
    }
}

struct Engine<'a> {
    client: &'a mut Client,
    emit: &'a dyn Fn(Event),
    shown: Vec<String>,
    /// Chats whose screen reaches further back than [`PAGE`] messages.
    depth: std::collections::HashMap<String, u32>,
    online: bool,
    link: Option<Linking>,
    /// The days the calendar shows.
    calendar: (i64, i64),
    /// The call history changed since it was last sent.
    calls: bool,
    agent: Option<std::sync::Arc<trillo_mcp::Hub>>,
    /// Brings back the end of each round of background downloads.
    files_tx: Sender<Command>,
    /// A round of background downloads is going on.
    keeping: bool,
    /// When the backup folder was last brought up to date.
    backed_up: Option<Instant>,
    /// The key of the chats' backup, if a password was chosen.
    chat_key: Option<trillo_core::chat_backup::BackupKey>,
}

const DAY_MS: i64 = 24 * 3600 * 1000;

/// Today, as the settings show it.
fn chrono_today() -> String {
    chrono::Local::now().format("%d/%m/%Y").to_string()
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl Engine<'_> {
    fn sync(&mut self) {
        match self.client.sync() {
            Ok(updates) => {
                if !self.online {
                    self.online = true;
                    (self.emit)(Event::Online(true));
                }
                let users = updates.iter().any(|u| matches!(u, Update::Users));
                self.calls |= updates.iter().any(|u| matches!(u, Update::Calls));
                for u in &updates {
                    match u {
                        Update::Trillo { chat_id, from } => (self.emit)(Event::Trillo {
                            chat: chat_id.clone(),
                            from: from.clone(),
                        }),
                        Update::Message(m)
                            if !m.sender.is_empty()
                                && m.sender != self.client.me()
                                && !matches!(m.content.body, Body::Trillo) =>
                        {
                            (self.emit)(Event::Incoming {
                                chat: m.chat_id.clone(),
                                from: m.sender.clone(),
                                preview: m.content.preview(),
                                call: match m.content.body {
                                    Body::Call { video } => Some(video),
                                    _ => None,
                                },
                            })
                        }
                        _ => {}
                    }
                }
                if !updates.is_empty() {
                    self.publish(users);
                }
                // A new colleague joins the team chat as soon as any member
                // sees them.
                if users {
                    self.team();
                }
                self.keep_files();
            }
            Err(e) => {
                tracing::warn!("sincronizzazione non riuscita: {e}");
                if self.online {
                    self.online = false;
                    (self.emit)(Event::Online(false));
                }
            }
        }
    }

    /// Downloads, on a thread of its own, the files this computer does
    /// not keep yet, then brings the backup folder up to date (at most
    /// once an hour). One round at a time; the next one starts when it
    /// ends with more to do, or after the next sync.
    fn keep_files(&mut self) {
        if self.keeping {
            return;
        }
        let Some(keep) = self.client.kept().cloned() else {
            return;
        };
        let todo = match self.client.missing_files(KEEP_BATCH) {
            Ok(todo) => todo,
            Err(e) => {
                tracing::warn!("file da scaricare non letti: {e}");
                return;
            }
        };
        let backup_due = todo.is_empty()
            && keep.backup().is_some()
            && self.backed_up.is_none_or(|at| at.elapsed() >= BACKUP_EVERY);
        // The chats: once a month, when a password was chosen.
        let month = trillo_protocol::api::usage_month(now_ms());
        let chats = match (&self.chat_key, keep.backup()) {
            (Some(key), Some(folder))
                if backup_due
                    && self.client.chat_backup_month().ok().flatten().as_ref() != Some(&month) =>
            {
                match self.client.chat_archive() {
                    Ok(archive) => Some((key.clone(), folder, archive)),
                    Err(e) => {
                        tracing::warn!("archivio delle chat non letto: {e}");
                        None
                    }
                }
            }
            _ => None,
        };
        if todo.is_empty() && !backup_due {
            return;
        }
        let backup = if backup_due {
            self.backed_up = Some(Instant::now());
            match self.client.backup_list() {
                Ok(list) => Some(list),
                Err(e) => {
                    tracing::warn!("elenco del backup non letto: {e}");
                    None
                }
            }
        } else {
            None
        };
        self.keeping = true;
        let api = self.client.api().clone();
        let tx = self.files_tx.clone();
        std::thread::spawn(move || {
            let full = todo.len() >= KEEP_BATCH;
            let mut gone = vec![];
            let mut stopped = false;
            for (blob, from) in todo {
                // Maybe in the backup folder already.
                if keep.get(&blob).is_some() {
                    continue;
                }
                match api.download_blob(&from) {
                    Ok(sealed) => keep.put(&blob, &sealed),
                    Err(e) if e.status() == Some(404) => gone.push(blob),
                    Err(e) => {
                        tracing::debug!("file non scaricato ora: {e}");
                        stopped = true;
                        break;
                    }
                }
            }
            if let Some(list) = backup {
                match keep.back_up(&list) {
                    Ok(0) => {}
                    Ok(n) => tracing::info!("backup dei file: {n} archivi aggiornati"),
                    Err(e) => tracing::warn!("backup dei file non riuscito: {e}"),
                }
            }
            if let Some((key, folder, archive)) = chats {
                let done = trillo_core::chat_backup::write(&folder, &key, &archive)
                    .map(|_| month)
                    .map_err(|e| e.to_string());
                let _ = tx.send(Command::ChatBackedUp(done));
            }
            let _ = tx.send(Command::FilesKept {
                gone,
                more: full && !stopped,
            });
        });
    }

    /// Brings back the chats of a backup file, with the key of the
    /// password chosen here.
    fn restore_chats(&mut self, path: &std::path::Path) -> Result<(), String> {
        let key = self
            .chat_key
            .as_ref()
            .ok_or("scrivi prima la password del backup delle chat")?;
        let archive = trillo_core::chat_backup::read(path, key)?;
        let size = self
            .client
            .restore_chats(&archive)
            .map_err(|e| format!("chat non ripristinate: {e}"))?;
        (self.emit)(Event::Notice(format!(
            "Backup letto: {} chat e {} messaggi; quelli che mancavano ora ci sono",
            size.chats, size.messages
        )));
        Ok(())
    }

    /// Creates the team chat on a new server, or adds newcomers to it.
    fn team(&mut self) {
        match self.client.ensure_team() {
            Ok(true) => self.publish(false),
            Ok(false) => {}
            Err(e) => tracing::warn!("gruppo del team non aggiornato: {e}"),
        }
    }

    /// The decrypted copy of a shared file that is copied or dragged out,
    /// downloaded the first time.
    fn clip_copy(&mut self, file: &trillo_core::content::FileRef) -> Result<PathBuf, String> {
        let path = crate::opener::clip_path(file)
            .ok_or_else(|| format!("«{}» non si può copiare: salvalo", file.name))?;
        if !path.is_file() {
            let bytes = self
                .client
                .download(file)
                .map_err(|e| format!("«{}» non scaricato: {e}", file.name))?;
            crate::opener::write_once(&path, &bytes)
                .map_err(|e| format!("«{}» non copiato: {e}", file.name))?;
        }
        Ok(path)
    }

    /// Puts a shared file on the clipboard (see [`Command::CopyFile`]).
    fn copy_file(&mut self, file: &trillo_core::content::FileRef) -> Result<(), String> {
        let path = self.clip_copy(file)?;
        arboard::Clipboard::new()
            .and_then(|mut c| {
                let _ = c.clear();
                c.set().file_list(&[&path])
            })
            .map_err(|e| format!("Appunti non disponibili: {e}"))?;
        (self.emit)(Event::Notice(format!(
            "«{}» copiato: incollalo dove vuoi",
            file.name
        )));
        Ok(())
    }

    fn handle(&mut self, cmd: Command) {
        // A download changes nothing in the chats: no need to send them again.
        let changes = !matches!(
            cmd,
            Command::Backup(_)
                | Command::ChatKey(_)
                | Command::ChatBackedUp(_)
                | Command::FilesKept { .. }
                | Command::LoadSticker(_)
                | Command::LoadPhoto(_)
                | Command::LoadVoice(_)
                | Command::LoadChatPhoto(_)
                | Command::LoadDocument(_)
                | Command::Download(_)
                | Command::OpenOutside { .. }
                | Command::CopyFile(_)
                | Command::PrepareDrag { .. }
                | Command::PlayVideo(_)
                | Command::Devices
                | Command::LinkStart
                | Command::LinkTick
                | Command::LinkStop
                | Command::Agent(AgentJob { writes: false, .. })
        );
        let result: Result<(), String> = match cmd {
            Command::ChatKey(key) => {
                self.chat_key = key;
                // A new password: a backup at once, then once a month.
                let _ = self.client.set_chat_backup_month(None);
                self.backed_up = None;
                self.keep_files();
                Ok(())
            }
            Command::ChatBackedUp(done) => match done {
                Ok(month) => {
                    let _ = self.client.set_chat_backup_month(Some(&month));
                    (self.emit)(Event::ChatBackup(chrono_today()));
                    Ok(())
                }
                Err(e) => Err(format!("backup delle chat non riuscito: {e}")),
            },
            Command::RestoreChats(path) => self.restore_chats(&path),
            Command::Backup(folder) => {
                if let Some(keep) = self.client.kept() {
                    keep.set_backup(folder);
                }
                self.backed_up = None;
                self.keep_files();
                Ok(())
            }
            Command::FilesKept { gone, more } => {
                self.keeping = false;
                for blob in gone {
                    if let Err(e) = self.client.ask_for_file(&blob) {
                        tracing::warn!("file non richiesto ai colleghi: {e}");
                    }
                }
                if more {
                    self.keep_files();
                }
                Ok(())
            }
            Command::Show(chats) => {
                self.depth.retain(|c, _| chats.contains(c));
                self.shown = chats;
                Ok(())
            }
            Command::MarkRead(chat) => self.client.mark_read(&chat).map_err(|e| e.to_string()),
            Command::Send { chat, body } => self
                .client
                .send(&chat, body)
                .map(|_| ())
                .map_err(|e| format!("messaggio non inviato: {e}")),
            Command::SendLinked { chat, body, link } => self.send_linked(&chat, body, link),
            Command::SendFile {
                chat,
                path,
                caption,
            } => self.send_file(&chat, &path, caption),
            Command::SendBytes {
                chat,
                name,
                bytes,
                caption,
            } => self.send_bytes(&chat, name, bytes, caption),
            Command::SendVoice {
                chat,
                data,
                duration_ms,
                waveform,
            } => self
                .client
                .upload_to(&chat, "vocale.trv", "audio/x-trillo-voice", &data)
                .and_then(|file| {
                    self.client.send(
                        &chat,
                        Body::Voice {
                            file,
                            duration_ms,
                            waveform,
                        },
                    )
                })
                .map(|_| ())
                .map_err(|e| format!("messaggio vocale non inviato: {e}")),
            Command::LoadVoice(file) => self
                .client
                .download(&file)
                .map(|data| {
                    (self.emit)(Event::Voice {
                        blob: file.blob.clone(),
                        data,
                    })
                })
                .map_err(|e| format!("messaggio vocale non scaricato: {e}")),
            Command::SendSticker {
                chat,
                sticker,
                png,
                known,
                label,
            } => self.send_sticker(&chat, sticker, &png, known, label),
            Command::LoadSticker(file) => {
                let png = self.client.download(&file);
                if let Err(e) = &png {
                    tracing::warn!("adesivo non scaricato: {e}");
                }
                (self.emit)(Event::Sticker {
                    blob: file.blob,
                    png: png.ok(),
                });
                Ok(())
            }
            Command::LoadChatPhoto(file) => {
                let bytes = self.client.download(&file);
                if let Err(e) = &bytes {
                    tracing::warn!("foto non scaricata: {e}");
                }
                (self.emit)(Event::ChatPhoto {
                    blob: file.blob,
                    bytes: bytes.ok(),
                });
                Ok(())
            }
            Command::LoadDocument(file) => {
                let bytes = self.client.download(&file);
                if let Err(e) = &bytes {
                    tracing::warn!("documento non scaricato: {e}");
                }
                (self.emit)(Event::Document {
                    blob: file.blob,
                    bytes: bytes.ok(),
                });
                Ok(())
            }
            Command::OpenOutside { file, path, opener } => {
                let bytes = if path.is_file() {
                    Ok(vec![])
                } else {
                    self.client.download(&file)
                };
                bytes
                    .map_err(|e| format!("«{}» non scaricato: {e}", file.name))
                    .and_then(|bytes| {
                        crate::opener::open(&path, &bytes, &opener).map_err(|e| {
                            tracing::warn!("file non aperto: {e}");
                            match opener {
                                crate::opener::Opener::Program(p) => format!(
                                    "{} non si è aperto: sceglilo di nuovo nelle Impostazioni, alla voce File",
                                    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
                                ),
                                _ => "Nessun programma del computer apre questo file: salvalo".into(),
                            }
                        })
                    })
            }
            Command::CopyFile(file) => self.copy_file(&file),
            Command::PrepareDrag { file, reply } => {
                // The answer goes back to whoever waits for it (the drop).
                let _ = reply.send(self.clip_copy(&file));
                Ok(())
            }
            Command::PlayVideo(file) => {
                let path = match crate::media::video_path(&file) {
                    None => Err("Questo video non si può aprire qui: salvalo".into()),
                    Some(path) if path.is_file() => Ok(path),
                    Some(path) => self
                        .client
                        .download(&file)
                        .map_err(|e| format!("Video non scaricato: {e}"))
                        .and_then(|bytes| {
                            crate::media::write_video(&path, &bytes)
                                .map(|()| path)
                                .map_err(|e| {
                                    tracing::warn!("video non scritto: {e}");
                                    "Video non scritto sul disco".to_string()
                                })
                        }),
                };
                (self.emit)(Event::Video {
                    blob: file.blob,
                    path,
                });
                Ok(())
            }
            Command::Files(chat) => self
                .client
                .files(&chat)
                .map(|messages| (self.emit)(Event::Files { chat, messages }))
                .map_err(|e| format!("file non letti: {e}")),
            Command::ReadTexts { files, done } => {
                let api = self.client.api().clone();
                std::thread::spawn(move || {
                    for file in files {
                        let Some(reader) = crate::files::reader_of(&file.name, file.size) else {
                            (done.0)(file.blob, Ok(None));
                            continue;
                        };
                        let Ok(sealed) = api.download_blob(&file.blob) else {
                            (done.0)(file.blob, Err(()));
                            continue;
                        };
                        let text = <[u8; 32]>::try_from(file.key.as_slice())
                            .ok()
                            .and_then(|key| trillo_crypto::files::decrypt_file(&key, &sealed).ok())
                            .and_then(|bytes| crate::files::text_of(reader, &bytes));
                        (done.0)(file.blob, Ok(text));
                    }
                });
                Ok(())
            }
            Command::Reach { chat, seq } => self
                .client
                .messages_from(&chat, seq)
                .map(|n| {
                    if n > PAGE {
                        self.depth.insert(chat, n + 10);
                    }
                })
                .map_err(|e| e.to_string()),
            Command::Download(file) => {
                let saved = self
                    .client
                    .download(&file)
                    .map_err(|e| format!("Download non riuscito: {e}"))
                    .and_then(|bytes| {
                        let dir = dirs::download_dir()
                            .or_else(dirs::home_dir)
                            .ok_or_else(|| "Non trovo la cartella Download".to_string())?;
                        let _ = std::fs::create_dir_all(&dir);
                        crate::opener::write_new(&dir, &file.name, &bytes)
                            .map_err(|e| format!("File non salvato: {e}"))
                    });
                (self.emit)(Event::Downloaded {
                    blob: file.blob.clone(),
                    saved,
                });
                Ok(())
            }
            Command::SaveFile { file, to } => self
                .client
                .download(&file)
                .map_err(|e| format!("download non riuscito: {e}"))
                .and_then(|bytes| {
                    std::fs::write(&to, bytes).map_err(|e| format!("file non salvato: {e}"))
                })
                // Like the arrow: the bubble then shows the folder.
                .map(|()| {
                    (self.emit)(Event::Downloaded {
                        blob: file.blob.clone(),
                        saved: Ok(to),
                    })
                }),
            Command::OpenDirect(user) => self
                .client
                .open_direct(&user)
                .map(|chat| (self.emit)(Event::Open(chat)))
                .map_err(|e| format!("chat non aperta: {e}")),
            Command::CreateGroup { title, members } => self
                .client
                .create_chat(ChatKind::Group, &members, Some(&title))
                .map(|chat| (self.emit)(Event::Open(chat)))
                .map_err(|e| format!("gruppo non creato: {e}")),
            Command::AddMembers { chat, members } => self
                .client
                .add_members(&chat, &members)
                .map_err(|e| format!("persone non aggiunte: {e}")),
            Command::RemoveMembers { chat, members } => self
                .client
                .remove_members(&chat, &members)
                .map_err(|e| format!("persone non tolte: {e}")),
            Command::SetPresence { presence, status } => self
                .client
                .set_presence(presence, status)
                .map_err(|e| format!("stato non cambiato: {e}")),
            Command::SetName(name) => self
                .client
                .set_name(&name)
                .map_err(|e| format!("nome non cambiato: {e}"))
                .map(|()| self.publish(true)),
            Command::SetPhoto(path) => {
                let picture = match path {
                    Some(path) => std::fs::read(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| crate::photo::prepare(&bytes))
                        .map(Some),
                    None => Ok(None),
                };
                picture
                    .map_err(|e| format!("foto non usata: {e}"))
                    .and_then(|jpeg| {
                        self.client
                            .set_photo(jpeg.as_deref())
                            .map_err(|e| format!("foto non cambiata: {e}"))
                    })
                    .map(|()| self.publish(true))
            }
            Command::LoadPhoto(avatar) => {
                let pixels = self
                    .client
                    .photo(&avatar)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| crate::photo::received(&bytes));
                if let Err(e) = &pixels {
                    tracing::warn!("foto profilo non scaricata: {e}");
                }
                (self.emit)(Event::Photo {
                    avatar,
                    pixels: pixels.ok(),
                });
                Ok(())
            }
            Command::SetPinned { chat, pinned } => self
                .client
                .set_pinned(&chat, pinned)
                .map_err(|e| e.to_string()),
            Command::SetMuted { chat, muted } => self
                .client
                .set_muted(&chat, muted)
                .map_err(|e| e.to_string()),
            Command::SetArchived { chat, archived } => self
                .client
                .set_archived(&chat, archived)
                .map_err(|e| e.to_string()),
            Command::DeleteForMe(chat) => self
                .client
                .delete_for_me(&chat)
                .map_err(|e| format!("chat non eliminata: {e}")),
            Command::DeleteForEveryone(chat) => self
                .client
                .delete_for_everyone(&chat)
                .map_err(|e| format!("gruppo non eliminato: {e}")),
            Command::HideMessage { chat, id } => self
                .client
                .hide_message(&chat, &id)
                .map_err(|e| format!("messaggio non eliminato: {e}")),
            Command::JoinCall {
                chat,
                video,
                announce,
            } => match self.client.join_call(&chat) {
                Ok(ticket) => {
                    let call = if announce {
                        match self.client.send(&chat, Body::Call { video }) {
                            Ok(sent) => Some(sent.id),
                            Err(e) => {
                                tracing::warn!("chiamata non annunciata: {e}");
                                None
                            }
                        }
                    } else {
                        None
                    };
                    self.calls = true;
                    (self.emit)(Event::CallReady {
                        chat,
                        video,
                        ticket,
                        call,
                    });
                    Ok(())
                }
                Err(e) => Err(format!("chiamata non avviata: {e}")),
            },
            Command::CallLeft {
                chat,
                joined_ms,
                left_ms,
                call,
            } => {
                self.calls = true;
                let left = Body::CallLeft {
                    joined_ms,
                    left_ms,
                    call,
                };
                if let Err(e) = self.client.send(&chat, left) {
                    tracing::warn!("uscita dalla chiamata non registrata: {e}");
                }
                Ok(())
            }
            Command::CallTraffic { bytes, seconds } => {
                if let Err(e) = self.client.report_call_usage(bytes, seconds) {
                    tracing::warn!("traffico della chiamata non registrato: {e}");
                }
                Ok(())
            }
            Command::Calendar { from_ms, to_ms } => {
                self.calendar = (from_ms, to_ms);
                Ok(())
            }
            Command::PlanEvent { chat, info } => self
                .client
                .plan_event(&chat, info)
                .map(|_| {
                    (self.emit)(Event::Notice(
                        "Riunione programmata: gli invitati la vedono già".into(),
                    ))
                })
                .map_err(|e| format!("riunione non programmata: {e}")),
            Command::MoveEvent { chat, event, info } => self
                .client
                .move_event(&chat, &event, info)
                .map(|_| (self.emit)(Event::Notice("Riunione aggiornata".into())))
                .map_err(|e| format!("riunione non aggiornata: {e}")),
            Command::CancelEvent { chat, event } => self
                .client
                .cancel_event(&chat, &event)
                .map(|_| (self.emit)(Event::Notice("Riunione annullata".into())))
                .map_err(|e| format!("riunione non annullata: {e}")),
            Command::AnswerEvent {
                chat,
                event,
                answer,
            } => self
                .client
                .answer_event(&chat, &event, answer)
                .map_err(|e| format!("risposta non inviata: {e}")),
            Command::UpdateStatus(status) => {
                (self.emit)(Event::UpdateStatus(status));
                Ok(())
            }
            Command::Devices => self.devices(),
            Command::RemoveDevice(device) => self
                .client
                .remove_device(&device)
                .map_err(|e| format!("dispositivo non scollegato: {e}"))
                .and_then(|()| self.devices()),
            Command::LinkStart => {
                self.link_stop();
                match self.client.offer_link() {
                    Ok(offer) => {
                        (self.emit)(Event::Link(LinkStep::Code {
                            address: offer.address(&self.client.account().server),
                            expires_at: offer.expires_at,
                        }));
                        self.link = Some(Linking {
                            offer,
                            device_name: None,
                            phone: None,
                        });
                    }
                    Err(e) => (self.emit)(Event::Link(LinkStep::Ended(format!(
                        "Non riesco a preparare il codice: {e}"
                    )))),
                }
                Ok(())
            }
            Command::LinkTick => {
                self.link_tick();
                Ok(())
            }
            Command::LinkAnswer(accept) => {
                self.link_answer(accept);
                Ok(())
            }
            Command::LinkStop => {
                self.link_stop();
                Ok(())
            }
            Command::Agent(AgentJob { job, .. }) => {
                job(self.client);
                Ok(())
            }
            Command::Sync | Command::Quit => Ok(()),
        };
        if let Err(e) = result {
            (self.emit)(Event::Error(e));
        }
        if changes {
            self.publish(false);
        } else if let Some(agent) = &self.agent {
            agent.scan(self.client);
        }
    }

    fn devices(&mut self) -> Result<(), String> {
        let list = self
            .client
            .devices()
            .map_err(|e| format!("elenco dei dispositivi non letto: {e}"))?;
        (self.emit)(Event::Devices(list));
        Ok(())
    }

    fn link_end(&mut self, why: &str) {
        self.link = None;
        (self.emit)(Event::Link(LinkStep::Ended(why.to_string())));
    }

    /// Gives up a request nobody was let in with. Once the yes is said the
    /// phone is linked, dialog or no dialog.
    fn link_stop(&mut self) {
        if self.link.as_ref().is_some_and(|l| l.phone.is_some()) {
            return;
        }
        if let Some(link) = self.link.take()
            && link.device_name.is_some()
        {
            // A phone is waiting for the answer: it is a no.
            let _ = self.client.answer_link(&link.offer, false);
        }
    }

    fn link_answer(&mut self, accept: bool) {
        let Some(link) = self.link.as_mut() else {
            return;
        };
        match self.client.answer_link(&link.offer, accept) {
            Ok(Some(device)) => {
                link.phone = Some((device, Instant::now()));
                (self.emit)(Event::Link(LinkStep::Sending));
            }
            Ok(None) if accept => {
                self.link_end("Collegamento non riuscito: riprova con un codice nuovo.");
            }
            Ok(None) => self.link = None,
            Err(e) => self.link_end(&format!("Collegamento non riuscito: {e}")),
        }
    }

    fn link_tick(&mut self) {
        let Some(link) = self.link.as_mut() else {
            return;
        };
        if let Some((phone, since)) = link.phone.clone() {
            let late = since.elapsed() > PHONE_PATIENCE;
            match self.client.hand_history(&link.offer, &phone) {
                Ok(Some(size)) => {
                    let device_name = link.device_name.clone().unwrap_or_default();
                    self.link = None;
                    (self.emit)(Event::Link(LinkStep::Done {
                        device: phone,
                        device_name,
                        chats: size.chats,
                        messages: size.messages,
                    }));
                    let _ = self.devices();
                    // What came in meanwhile is shown now.
                    self.sync();
                }
                Ok(None) if late => self.link_end(
                    "Il telefono non ha finito di collegarsi. Riprova con un codice nuovo.",
                ),
                Ok(None) => {}
                Err(e) if late => self.link_end(&format!(
                    "Il telefono è collegato, ma le chat di prima non sono passate: {e}"
                )),
                Err(e) => tracing::warn!("cronologia non ancora passata: {e}"),
            }
            return;
        }
        match self.client.link_progress(&link.offer) {
            Ok(LinkProgress::Waiting) => {
                if link.device_name.is_none() && now_ms() > link.offer.expires_at {
                    self.link_end("Il codice è scaduto.");
                }
            }
            Ok(LinkProgress::Asked { code, device_name }) => {
                if link.device_name.is_none() {
                    link.device_name = Some(device_name.clone());
                    (self.emit)(Event::Link(LinkStep::Asked { code, device_name }));
                    // Only a phone with a valid proof of the QR gets here
                    // (one without is `Forged`): it is let in without asking.
                    self.link_answer(true);
                }
            }
            Ok(LinkProgress::Forged) => {
                let _ = self.client.answer_link(&link.offer, false);
                self.link_end(
                    "Qualcuno ha usato il codice senza averlo letto da questo schermo: \
                     l'ho annullato. Riprova con un codice nuovo.",
                );
            }
            Ok(LinkProgress::Refused) => self.link_end("Collegamento annullato."),
            Ok(LinkProgress::Confirmed) => {}
            // No line just now: the next tick asks again.
            Err(e) => tracing::debug!("collegamento: {e}"),
        }
    }

    fn send_linked(&mut self, chat: &str, mut body: Body, job: LinkJob) -> Result<(), String> {
        let fetched = match job {
            LinkJob::Ready(f) => Some(f),
            LinkJob::Fetch(url) => crate::links::fetch(&url),
        };
        if let (Some(f), Body::Text { link, .. }) = (fetched, &mut body) {
            // Without its picture if the picture does not go up.
            let image = f.image.as_ref().and_then(|bytes| {
                let file = self
                    .client
                    .upload_to(chat, "anteprima.jpg", "image/jpeg", bytes)
                    .ok()?;
                // My own copy shows at once, without downloading it back.
                (self.emit)(Event::ChatPhoto {
                    blob: file.blob.clone(),
                    bytes: Some(bytes.clone()),
                });
                Some(file)
            });
            *link = Some(trillo_core::content::LinkPreview {
                url: f.url,
                title: f.title,
                description: f.description,
                site: f.site,
                image,
            });
        }
        self.client
            .send(chat, body)
            .map(|_| ())
            .map_err(|e| format!("messaggio non inviato: {e}"))
    }

    fn send_file(
        &mut self,
        chat: &str,
        path: &std::path::Path,
        caption: String,
    ) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("file non letto: {e}"))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        self.send_bytes(chat, name, bytes, caption)
    }

    fn send_bytes(
        &mut self,
        chat: &str,
        name: String,
        bytes: Vec<u8>,
        caption: String,
    ) -> Result<(), String> {
        let mime = mime_for(&name);
        let file = self
            .client
            .upload_to(chat, &name, mime, &bytes)
            .map_err(|e| format!("file non inviato: {e}"))?;
        // My own photo shows at once, without downloading it back.
        if crate::media::kind(&file) == crate::media::Kind::Photo {
            (self.emit)(Event::ChatPhoto {
                blob: file.blob.clone(),
                bytes: Some(bytes),
            });
        }
        self.client
            .send(
                chat,
                Body::File {
                    file,
                    caption,
                    forwarded_from: None,
                },
            )
            .map(|_| ())
            .map_err(|e| format!("file non inviato: {e}"))
    }

    fn send_sticker(
        &mut self,
        chat: &str,
        sticker: String,
        png: &[u8],
        known: Option<trillo_core::content::FileRef>,
        label: String,
    ) -> Result<(), String> {
        let file = match known {
            Some(file) => file,
            None => {
                let file = self
                    .client
                    .upload("adesivo.png", "image/png", png)
                    .map_err(|e| format!("adesivo non inviato: {e}"))?;
                (self.emit)(Event::StickerSent {
                    sticker,
                    file: file.clone(),
                });
                file
            }
        };
        self.client
            .send(chat, Body::Sticker { file, label })
            .map(|_| ())
            .map_err(|e| format!("adesivo non inviato: {e}"))
    }

    /// Sends the chat list and the chats on screen.
    fn publish(&mut self, users: bool) {
        if users && let Ok(list) = self.client.users() {
            (self.emit)(Event::Users(list));
        }
        if let Ok(chats) = self.client.chats() {
            (self.emit)(Event::Chats(chats));
        }
        let (from, to) = self.calendar;
        let now = now_ms();
        if let (Ok(events), Ok(soon)) = (
            self.client.events_between(from, to),
            self.client.events_between(now - DAY_MS, now + 14 * DAY_MS),
        ) {
            let me = self.client.me().to_string();
            let upcoming = soon
                .into_iter()
                .filter(|e| e.occupies(&me) && e.info.end_ms > now)
                .collect();
            (self.emit)(Event::Calendar { events, upcoming });
        }
        if std::mem::take(&mut self.calls) {
            match self.client.calls(400) {
                Ok(calls) => (self.emit)(Event::Calls(calls)),
                Err(e) => tracing::warn!("cronologia chiamate non letta: {e}"),
            }
        }
        let mut seen = HashSet::new();
        for chat in self.shown.clone() {
            if !seen.insert(chat.clone()) {
                continue;
            }
            let limit = self.depth.get(&chat).copied().unwrap_or(PAGE);
            if let Ok(messages) = self.client.messages(&chat, None, limit) {
                let me = self.client.me().to_string();
                let read_by_last = messages
                    .iter()
                    .rev()
                    .find(|m| m.sender == me)
                    .and_then(|m| self.client.read_by(&chat, m.seq).ok())
                    .unwrap_or(0);
                (self.emit)(Event::Messages {
                    chat,
                    messages,
                    read_by_last,
                });
            }
        }
        if let Some(agent) = &self.agent {
            agent.scan(self.client);
        }
    }
}

/// A MIME type from the file name, for previews on the other side.
pub fn mime_for(name: &str) -> &'static str {
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "m4v" => "video/x-m4v",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "3gp" => "video/3gpp",
        "zip" => "application/zip",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

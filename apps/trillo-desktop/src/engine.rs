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

use trillo_core::client::{Client, Update};
use trillo_core::content::Body;
use trillo_core::live::{Live, Signal};
use trillo_core::store::{ChatSummary, Message, User};
use trillo_protocol::{Presence, api::ChatKind};

/// Messages kept on screen per chat (older ones load on demand).
const PAGE: u32 = 120;

/// What the window asks for.
#[derive(Debug)]
pub enum Command {
    /// The set of chats on screen changed (up to four side by side).
    Show(Vec<String>),
    /// Mark a chat read (it is on screen and the window has focus).
    MarkRead(String),
    Send {
        chat: String,
        body: Body,
    },
    SendFile {
        chat: String,
        path: PathBuf,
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
    SetPinned {
        chat: String,
        pinned: bool,
    },
    SetMuted {
        chat: String,
        muted: bool,
    },
    /// Join the call of a chat (answered with [`Event::CallReady`]); with
    /// `announce`, the chat is told that a call started.
    JoinCall {
        chat: String,
        video: bool,
        announce: bool,
    },
    Sync,
    Quit,
}

/// What the engine reports.
#[derive(Debug, Clone)]
pub enum Event {
    /// Signed in: my user id.
    Ready {
        me: String,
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
    },
    /// A voice message, downloaded and decrypted (still encoded).
    Voice {
        blob: String,
        data: Vec<u8>,
    },
    /// Something went wrong; a short sentence for the user.
    Error(String),
    /// Something worked; a short sentence for the user.
    Notice(String),
}

/// How to get an account.
pub struct Start {
    pub data_dir: PathBuf,
    pub server: String,
    pub team_secret: String,
    pub name: String,
    pub device_name: String,
}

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
        online: false,
    };
    // Start from the local archive, then catch up.
    if let Err(e) = engine.client.refresh_users() {
        tracing::warn!("rubrica non aggiornata: {e}");
    }
    let _ = engine.client.refresh_key_packages();
    engine.publish(true);
    engine.sync();
    engine.team();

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
    online: bool,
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

    /// Creates the team chat on a new server, or adds newcomers to it.
    fn team(&mut self) {
        match self.client.ensure_team() {
            Ok(true) => self.publish(false),
            Ok(false) => {}
            Err(e) => tracing::warn!("gruppo del team non aggiornato: {e}"),
        }
    }

    fn handle(&mut self, cmd: Command) {
        let result: Result<(), String> = match cmd {
            Command::Show(chats) => {
                self.shown = chats;
                Ok(())
            }
            Command::MarkRead(chat) => self.client.mark_read(&chat).map_err(|e| e.to_string()),
            Command::Send { chat, body } => self
                .client
                .send(&chat, body)
                .map(|_| ())
                .map_err(|e| format!("messaggio non inviato: {e}")),
            Command::SendFile {
                chat,
                path,
                caption,
            } => self.send_file(&chat, &path, caption),
            Command::SendVoice {
                chat,
                data,
                duration_ms,
                waveform,
            } => self
                .client
                .upload("vocale.trv", "audio/x-trillo-voice", &data)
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
            Command::SaveFile { file, to } => self
                .client
                .download(&file)
                .map_err(|e| format!("download non riuscito: {e}"))
                .and_then(|bytes| {
                    std::fs::write(&to, bytes).map_err(|e| format!("file non salvato: {e}"))
                })
                .map(|()| {
                    (self.emit)(Event::Notice(format!(
                        "Salvato in {}",
                        to.parent()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default()
                    )))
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
            Command::SetPinned { chat, pinned } => self
                .client
                .set_pinned(&chat, pinned)
                .map_err(|e| e.to_string()),
            Command::SetMuted { chat, muted } => self
                .client
                .set_muted(&chat, muted)
                .map_err(|e| e.to_string()),
            Command::JoinCall {
                chat,
                video,
                announce,
            } => match self.client.join_call(&chat) {
                Ok(ticket) => {
                    if announce && let Err(e) = self.client.send(&chat, Body::Call { video }) {
                        tracing::warn!("chiamata non annunciata: {e}");
                    }
                    (self.emit)(Event::CallReady {
                        chat,
                        video,
                        ticket,
                    });
                    Ok(())
                }
                Err(e) => Err(format!("chiamata non avviata: {e}")),
            },
            Command::Sync | Command::Quit => Ok(()),
        };
        if let Err(e) = result {
            (self.emit)(Event::Error(e));
        }
        self.publish(false);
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
        let mime = mime_for(&name);
        let file = self
            .client
            .upload(&name, mime, &bytes)
            .map_err(|e| format!("file non inviato: {e}"))?;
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

    /// Sends the chat list and the chats on screen.
    fn publish(&mut self, users: bool) {
        if users && let Ok(list) = self.client.users() {
            (self.emit)(Event::Users(list));
        }
        if let Ok(chats) = self.client.chats() {
            (self.emit)(Event::Chats(chats));
        }
        let mut seen = HashSet::new();
        for chat in self.shown.clone() {
            if !seen.insert(chat.clone()) {
                continue;
            }
            if let Ok(messages) = self.client.messages(&chat, None, PAGE) {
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
        "zip" => "application/zip",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

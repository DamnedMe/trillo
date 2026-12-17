//! The engine of one browser: a [`Client`] driven by JSON commands.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use trillo_core::client::{Client, ClientError, ClientResult, LinkEnd, LinkRequest};
use trillo_core::content::{Body, EventInfo, FileRef, LinkPreview, Rsvp};
use trillo_core::store::CallOutcome;
use trillo_media::voice;
use trillo_protocol::Presence;
use trillo_protocol::api::ChatKind;
use wasm_bindgen::prelude::*;

use crate::view::{AccountView, ChatView, EventView, MessageView, UpdateView, UserView};

/// Where this browser keeps the account, inside the pool of files.
const DATA_DIR: &str = "/trillo";
/// Messages given per request when the page does not say.
const DEFAULT_PAGE: u32 = 50;

/// What the page can ask. In JSON: `{"cmd": "send_text", "chat": "…", "text": "…"}`.
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Opens the account saved in this browser, if any. Answer: the
    /// account, or `null`.
    Open,
    /// Creates the account of this browser on a server, with the team code.
    Register {
        server: String,
        team_secret: String,
        display_name: String,
        device_name: String,
    },
    /// First step of joining an account that lives on a computer: `code`
    /// is what its QR carries after `#collega=`. Answer: the six digits to
    /// compare with the ones the computer shows.
    LinkBegin {
        server: String,
        code: String,
        device_name: String,
    },
    /// Asks whether the computer said yes. Answer: `{"state": "waiting"}`,
    /// `{"state": "refused"}` or `{"state": "linked", "account": …}`.
    LinkCollect,
    /// Whether this phone, just linked, still waits for the chat history
    /// from the computer. Answer: `{"waiting": true}`. While it waits,
    /// `sync` brings nothing.
    HistoryState,
    /// Takes the history if the computer has left it. Answer:
    /// `{"state": "waiting"}` or `{"state": "done", "chats": 3, "messages": 120}`.
    HistoryTake,
    /// Goes on without the history.
    HistorySkip,
    /// The devices of the account. Answer: a list with `device_id`, `name`,
    /// `created_at`, `last_seen` and `current`.
    Devices,
    /// Signs another device of the account out for good.
    RemoveDevice {
        device: String,
    },
    /// The account in use, or `null`.
    Account,
    /// Fetches what is new. Answer: the list of updates.
    Sync,
    /// Reads the colleagues again from the server.
    RefreshUsers,
    /// Joins or creates the team chat. Answer: whether the chat list changed.
    EnsureTeam,
    Users,
    Chats,
    Messages {
        chat: String,
        #[serde(default)]
        before: Option<u64>,
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Opens (or creates) the chat with one colleague. Answer: its id.
    OpenDirect {
        user: String,
    },
    /// Starts a group with these colleagues. Answer: its id.
    CreateGroup {
        title: String,
        members: Vec<String>,
    },
    SendText {
        chat: String,
        text: String,
    },
    /// Sends the nudge.
    SendTrillo {
        chat: String,
    },
    /// Changes my presence, and my status line when `status` is there.
    SetPresence {
        presence: Presence,
        #[serde(default)]
        status: Option<String>,
    },
    /// Takes my profile photo away (a new one is an [`Upload::SetPhoto`]).
    RemovePhoto,
    /// The next event on my calendar that is not over, or `null`.
    NextEvent,
    MarkRead {
        chat: String,
    },
    /// Sends a message the page can make by itself: a reply, a reaction,
    /// a poll, a vote, an edit, a withdrawal, or something forwarded (a
    /// file goes again with the reference it already has). Answer: its id.
    Send {
        chat: String,
        body: Body,
    },
    /// What the page at `url` says about itself, read by the server (the
    /// browser cannot read other sites). Answer: a `PagePreview`.
    Preview {
        url: String,
    },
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
    DeleteForMe {
        chat: String,
    },
    /// Deletes a group I created, for everyone.
    DeleteForEveryone {
        chat: String,
    },
    /// "Elimina per me" on one message: gone here and on my other devices.
    HideMessage {
        chat: String,
        id: String,
    },
    /// The events that touch `from_ms..to_ms`, for the calendar.
    Events {
        from_ms: i64,
        to_ms: i64,
    },
    /// Plans a meeting for the members of `chat`. Answer: its id.
    PlanEvent {
        chat: String,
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
    /// What it takes to enter the call of a chat. Answer: `url` of the
    /// media server, a `token` for the room, and the `key` only the chat's
    /// members can derive (64 hex digits).
    JoinCall {
        chat: String,
    },
    /// What this phone received from the call server since its last report
    /// and for how many seconds it was in the call: added to the team's
    /// monthly total, which warns before the free plan runs out.
    CallTraffic {
        bytes: u64,
        seconds: u64,
    },
    /// Tells the chat that a call has started (the others' devices ring).
    /// The page asks for it once it is in the call: nobody is called into
    /// a room its starter could not enter. Answer: the message's id.
    AnnounceCall {
        chat: String,
        #[serde(default)]
        video: bool,
    },
    /// The calls started in my chats, newest first. Answer: a list with
    /// `chat_id`, `id`, `sender`, `at` and `video`.
    Calls {
        #[serde(default)]
        limit: Option<u32>,
    },
    /// The server's key for notifications: what the browser's
    /// `PushManager.subscribe` wants as `applicationServerKey`.
    PushKey,
    /// Where this phone wants its notifications: the three fields of the
    /// browser's subscription. To be sent again when a chat is silenced or
    /// not any more: the list of silenced chats goes with it.
    PushSubscribe {
        endpoint: String,
        p256dh: String,
        auth: String,
    },
    /// No more notifications for this phone.
    PushUnsubscribe,
}

/// What the page can ask together with bytes of its own
/// ([`Engine::call_with`]).
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Upload {
    /// Sends the bytes as a file. Answer: the message's id.
    SendFile {
        chat: String,
        name: String,
        #[serde(default)]
        mime: String,
        #[serde(default)]
        caption: String,
    },
    /// Sends a voice message: the bytes are what the microphone heard, as
    /// 16-bit samples (little endian), one channel, 16 kHz. Answer: the
    /// message's id.
    SendVoice { chat: String },
    /// Sets my profile photo: the bytes are a small square picture the page
    /// already cut (JPEG or PNG, at most 512 KB).
    SetPhoto,
    /// Sends a text with the preview of its first link: the bytes are the
    /// page's picture already made small (JPEG), or none. Answer: the
    /// message's id.
    SendLinked {
        chat: String,
        text: String,
        #[serde(default)]
        reply_to: Option<String>,
        link: LinkMeta,
    },
}

/// A link preview without its picture, as the page hands it over.
#[derive(Debug, Deserialize)]
pub struct LinkMeta {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub site: String,
}

/// What the page can ask to get bytes back ([`Engine::bytes`]).
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Fetch {
    /// A file, a picture or a sticker of a message, decrypted.
    File { file: FileRef },
    /// A voice message as a WAV file, which every browser plays.
    Voice { file: FileRef },
    /// A colleague's profile photo: their `avatar`, as it is.
    Photo { avatar: String },
}

/// The shortest voice message worth sending: less is a slip of the finger.
const SHORTEST_VOICE_MS: u32 = 500;

/// The answer to a command, as JSON.
#[derive(Serialize)]
struct Answer {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
    /// What went wrong, in words for the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    /// The server's status code, when the server refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
}

/// A result as the JSON the page reads.
fn answer(result: ClientResult<Value>) -> String {
    let answer = match result {
        Ok(value) => Answer {
            ok: true,
            value: Some(value),
            error: None,
            status: None,
        },
        Err(e) => Answer {
            ok: false,
            value: None,
            status: match &e {
                ClientError::Api(api) => api.status(),
                _ => None,
            },
            error: Some(e.to_string()),
        },
    };
    serde_json::to_string(&answer)
        .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"risposta non scrivibile\"}".into())
}

/// The engine. One per worker; create it after [`crate::start`].
#[wasm_bindgen]
pub struct Engine {
    client: Option<Client>,
    /// A request to be linked that waits for the computer's answer.
    link: Option<LinkRequest>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl Engine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            client: None,
            link: None,
        }
    }

    /// Runs one [`Command`] given as JSON and gives back JSON:
    /// `{"ok": true, "value": …}` or `{"ok": false, "error": "…"}`.
    /// It never throws.
    pub fn call(&mut self, command: &str) -> String {
        match serde_json::from_str::<Command>(command) {
            Err(e) => answer(Err(ClientError::Other(format!("comando non valido: {e}")))),
            Ok(command) => answer(self.run(command)),
        }
    }

    /// Runs one [`Upload`] given as JSON, with the bytes it is about, and
    /// answers like [`Engine::call`].
    pub fn call_with(&mut self, command: &str, data: &[u8]) -> String {
        match serde_json::from_str::<Upload>(command) {
            Err(e) => answer(Err(ClientError::Other(format!("comando non valido: {e}")))),
            Ok(upload) => answer(self.upload(upload, data)),
        }
    }

    /// Runs one [`Fetch`] given as JSON and gives the bytes. It throws, in
    /// words for the person, when they cannot be had.
    pub fn bytes(&mut self, command: &str) -> Result<Vec<u8>, JsError> {
        let fetch = serde_json::from_str::<Fetch>(command)
            .map_err(|e| JsError::new(&format!("comando non valido: {e}")))?;
        self.fetch(fetch).map_err(|e| JsError::new(&e.to_string()))
    }

    /// The address of the live connection, for the worker's own WebSocket.
    /// `undefined` without an account; throws if the server cannot be
    /// reached, so the caller tries again later.
    ///
    /// A browser cannot put a header on a WebSocket, so the address carries
    /// a ticket the server gives for one connection in the next minute: the
    /// token itself never travels in an address.
    pub fn socket_url(&self) -> Result<Option<String>, JsError> {
        let Some(client) = self.client.as_ref() else {
            return Ok(None);
        };
        let ticket = client
            .api()
            .socket_ticket()
            .map_err(|e| JsError::new(&e.to_string()))?
            .ticket;
        Ok(Some(format!(
            "{}?ticket={ticket}",
            client.api().socket_url()
        )))
    }
}

impl Engine {
    fn run(&mut self, command: Command) -> ClientResult<Value> {
        match command {
            Command::Open => {
                if self.client.is_none() {
                    self.client = Client::open(Path::new(DATA_DIR))?;
                }
                Ok(self.account())
            }
            Command::Register {
                server,
                team_secret,
                display_name,
                device_name,
            } => {
                if self.client.is_some() {
                    return Err(ClientError::Other(
                        "questo browser ha già un account".into(),
                    ));
                }
                self.client = Some(Client::register(
                    Path::new(DATA_DIR),
                    &server,
                    &team_secret,
                    &display_name,
                    &device_name,
                )?);
                Ok(self.account())
            }
            Command::LinkBegin {
                server,
                code,
                device_name,
            } => {
                if self.client.is_some() {
                    return Err(ClientError::Other(
                        "questo browser ha già un account".into(),
                    ));
                }
                let request = LinkRequest::begin(&server, &code, &device_name)?;
                let digits = request.code().to_string();
                self.link = Some(request);
                Ok(json!({ "code": digits }))
            }
            Command::LinkCollect => {
                let request = self.link.as_ref().ok_or_else(|| {
                    ClientError::Other(
                        "nessun collegamento in corso: inquadra di nuovo il codice".into(),
                    )
                })?;
                match request.collect(Path::new(DATA_DIR))? {
                    LinkEnd::Waiting => Ok(json!({ "state": "waiting" })),
                    LinkEnd::Refused => {
                        self.link = None;
                        Ok(json!({ "state": "refused" }))
                    }
                    LinkEnd::Linked(client) => {
                        self.link = None;
                        self.client = Some(*client);
                        Ok(json!({ "state": "linked", "account": self.account() }))
                    }
                }
            }
            Command::HistoryState => Ok(json!({ "waiting": self.client()?.awaits_history()? })),
            Command::HistoryTake => Ok(match self.client()?.take_history()? {
                None => json!({ "state": "waiting" }),
                Some(size) => {
                    json!({ "state": "done", "chats": size.chats, "messages": size.messages })
                }
            }),
            Command::HistorySkip => {
                self.client()?.skip_history()?;
                Ok(Value::Null)
            }
            Command::Devices => Ok(json!(self.client()?.devices()?)),
            Command::RemoveDevice { device } => {
                self.client()?.remove_device(&device)?;
                Ok(Value::Null)
            }
            Command::Account => Ok(self.account()),
            Command::Sync => {
                let updates: Vec<UpdateView> =
                    self.client()?.sync()?.into_iter().map(Into::into).collect();
                Ok(json!(updates))
            }
            Command::RefreshUsers => {
                self.client()?.refresh_users()?;
                Ok(Value::Null)
            }
            Command::EnsureTeam => Ok(json!(self.client()?.ensure_team()?)),
            Command::Users => {
                let users: Vec<UserView> = self
                    .client()?
                    .users()?
                    .into_iter()
                    .map(Into::into)
                    .collect();
                Ok(json!(users))
            }
            Command::Chats => {
                let chats: Vec<ChatView> = self
                    .client()?
                    .chats()?
                    .into_iter()
                    .map(Into::into)
                    .collect();
                Ok(json!(chats))
            }
            Command::Messages {
                chat,
                before,
                limit,
            } => {
                let client = self.client()?;
                let me = client.me().to_string();
                let mut messages: Vec<MessageView> = client
                    .messages(&chat, before, limit.unwrap_or(DEFAULT_PAGE))?
                    .into_iter()
                    .map(Into::into)
                    .collect();
                for message in messages.iter_mut().filter(|m| m.sender == me) {
                    message.read_by = client.read_by(&chat, message.seq)?;
                }
                Ok(json!(messages))
            }
            Command::OpenDirect { user } => Ok(json!(self.client()?.open_direct(&user)?)),
            Command::CreateGroup { title, members } => Ok(json!(self.client()?.create_chat(
                ChatKind::Group,
                &members,
                Some(&title)
            )?)),
            Command::SendText { chat, text } => {
                let content = self.client()?.send_text(&chat, &text)?;
                Ok(json!(content.id))
            }
            Command::SendTrillo { chat } => {
                let content = self.client()?.send(&chat, Body::Trillo)?;
                Ok(json!(content.id))
            }
            Command::SetPresence { presence, status } => {
                self.client()?.set_presence(presence, status)?;
                Ok(Value::Null)
            }
            Command::RemovePhoto => {
                self.client()?.set_photo(None)?;
                Ok(Value::Null)
            }
            Command::NextEvent => Ok(json!(self.client()?.next_event()?.map(EventView::from))),
            Command::MarkRead { chat } => {
                self.client()?.mark_read(&chat)?;
                Ok(Value::Null)
            }
            Command::Preview { url } => Ok(json!(self.client()?.api().page_preview(&url)?)),
            Command::Send { chat, body } => {
                if !matches!(
                    body,
                    Body::Text { .. }
                        | Body::File { .. }
                        | Body::Voice { .. }
                        | Body::Sticker { .. }
                        | Body::Poll { .. }
                        | Body::Vote { .. }
                        | Body::Reaction { .. }
                        | Body::Edit { .. }
                        | Body::Delete { .. }
                        | Body::CallLeft { .. }
                ) {
                    return Err(ClientError::Other(
                        "questo tipo di messaggio non si manda da qui".into(),
                    ));
                }
                if let Body::Poll {
                    question, options, ..
                } = &body
                {
                    let filled = options.iter().filter(|o| !o.trim().is_empty()).count();
                    if question.trim().is_empty() || filled < 2 || filled != options.len() {
                        return Err(ClientError::Other(
                            "a un sondaggio servono una domanda e almeno due risposte".into(),
                        ));
                    }
                }
                Ok(json!(self.client()?.send(&chat, body)?.id))
            }
            Command::SetPinned { chat, pinned } => {
                self.client()?.set_pinned(&chat, pinned)?;
                Ok(Value::Null)
            }
            Command::SetMuted { chat, muted } => {
                self.client()?.set_muted(&chat, muted)?;
                Ok(Value::Null)
            }
            Command::SetArchived { chat, archived } => {
                self.client()?.set_archived(&chat, archived)?;
                Ok(Value::Null)
            }
            Command::DeleteForMe { chat } => {
                self.client()?.delete_for_me(&chat)?;
                Ok(Value::Null)
            }
            Command::DeleteForEveryone { chat } => {
                self.client()?.delete_for_everyone(&chat)?;
                Ok(Value::Null)
            }
            Command::HideMessage { chat, id } => {
                self.client()?.hide_message(&chat, &id)?;
                Ok(Value::Null)
            }
            Command::Events { from_ms, to_ms } => {
                let events: Vec<EventView> = self
                    .client()?
                    .events_between(from_ms, to_ms)?
                    .into_iter()
                    .map(Into::into)
                    .collect();
                Ok(json!(events))
            }
            Command::PlanEvent { chat, info } => {
                Ok(json!(self.client()?.plan_event(&chat, info)?.id))
            }
            Command::CancelEvent { chat, event } => {
                self.client()?.cancel_event(&chat, &event)?;
                Ok(Value::Null)
            }
            Command::AnswerEvent {
                chat,
                event,
                answer,
            } => {
                self.client()?.answer_event(&chat, &event, answer)?;
                Ok(Value::Null)
            }
            Command::JoinCall { chat } => {
                let ticket = self.client()?.join_call(&chat)?;
                let key: String = ticket.key.iter().map(|b| format!("{b:02x}")).collect();
                Ok(json!({ "url": ticket.url, "token": ticket.token, "key": key }))
            }
            Command::CallTraffic { bytes, seconds } => {
                self.client()?.report_call_usage(bytes, seconds)?;
                Ok(Value::Null)
            }
            Command::AnnounceCall { chat, video } => {
                Ok(json!(self.client()?.send(&chat, Body::Call { video })?.id))
            }
            Command::PushKey => Ok(json!(self.client()?.push_key()?)),
            Command::PushSubscribe {
                endpoint,
                p256dh,
                auth,
            } => {
                self.client()?.subscribe_push(&endpoint, &p256dh, &auth)?;
                Ok(Value::Null)
            }
            Command::PushUnsubscribe => {
                self.client()?.unsubscribe_push()?;
                Ok(Value::Null)
            }
            Command::Calls { limit } => {
                let client = self.client()?;
                let me = client.me().to_string();
                let calls: Vec<Value> = client
                    .calls(limit.unwrap_or(30).min(500))?
                    .into_iter()
                    .map(|c| {
                        let outcome = match c.outcome(&me) {
                            CallOutcome::Unknown => "unknown",
                            CallOutcome::Answered => "answered",
                            CallOutcome::Missed => "missed",
                            CallOutcome::NoAnswer => "no_answer",
                        };
                        json!({
                            "chat_id": c.chat_id,
                            "id": c.id,
                            "sender": c.sender,
                            "at": c.at,
                            "video": c.video,
                            "people": c.people,
                            "until": c.until,
                            "open_since": c.open_since,
                            "duration_ms": c.duration_ms(),
                            "outcome": outcome,
                        })
                    })
                    .collect();
                Ok(json!(calls))
            }
        }
    }

    fn upload(&mut self, upload: Upload, data: &[u8]) -> ClientResult<Value> {
        let client = self.client()?;
        match upload {
            Upload::SendFile {
                chat,
                name,
                mime,
                caption,
            } => {
                if data.is_empty() {
                    return Err(ClientError::Other("il file è vuoto".into()));
                }
                let name = if name.trim().is_empty() {
                    "file".to_string()
                } else {
                    name
                };
                let file = client.upload_to(&chat, &name, &mime, data)?;
                let body = Body::File {
                    file,
                    caption,
                    forwarded_from: None,
                };
                Ok(json!(client.send(&chat, body)?.id))
            }
            Upload::SendLinked {
                chat,
                text,
                reply_to,
                link,
            } => {
                if text.trim().is_empty() || link.title.trim().is_empty() {
                    return Err(ClientError::Other("messaggio vuoto".into()));
                }
                // Without its picture if the picture does not go up.
                let image = if data.is_empty() {
                    None
                } else {
                    client
                        .upload_to(&chat, "anteprima.jpg", "image/jpeg", data)
                        .ok()
                };
                let body = Body::Text {
                    text,
                    reply_to,
                    forwarded_from: None,
                    link: Some(LinkPreview {
                        url: link.url,
                        title: link.title,
                        description: link.description,
                        site: link.site,
                        image,
                    }),
                };
                Ok(json!(client.send(&chat, body)?.id))
            }
            Upload::SetPhoto => {
                client.set_photo(Some(data))?;
                Ok(Value::Null)
            }
            Upload::SendVoice { chat } => {
                let mut pcm: Vec<i16> = data
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| i16::from_le_bytes(*pair))
                    .collect();
                pcm.truncate((voice::RATE * voice::MAX_SECONDS) as usize);
                let duration_ms = voice::duration_ms(&pcm);
                if duration_ms < SHORTEST_VOICE_MS {
                    return Err(ClientError::Other(
                        "il messaggio vocale è troppo corto".into(),
                    ));
                }
                let waveform = voice::waveform(&pcm, voice::WAVEFORM_BARS);
                // The same name and kind the desktop gives its own.
                let file = client.upload_to(
                    &chat,
                    "vocale.trv",
                    "audio/x-trillo-voice",
                    &voice::encode(&pcm),
                )?;
                let body = Body::Voice {
                    file,
                    duration_ms,
                    waveform,
                };
                Ok(json!(client.send(&chat, body)?.id))
            }
        }
    }

    fn fetch(&mut self, fetch: Fetch) -> ClientResult<Vec<u8>> {
        let client = self.client()?;
        match fetch {
            Fetch::File { file } => client.download(&file),
            Fetch::Photo { avatar } => client.photo(&avatar),
            Fetch::Voice { file } => {
                let pcm = voice::decode(&client.download(&file)?)
                    .map_err(|e| ClientError::Other(e.to_string()))?;
                Ok(voice::to_wav(&pcm))
            }
        }
    }

    fn client(&mut self) -> ClientResult<&mut Client> {
        self.client
            .as_mut()
            .ok_or_else(|| ClientError::Other("nessun account in questo browser".into()))
    }

    fn account(&self) -> Value {
        match &self.client {
            Some(client) => json!(AccountView::from(client.account())),
            None => Value::Null,
        }
    }
}

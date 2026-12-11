//! The engine of one browser: a [`Client`] driven by JSON commands.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use trillo_core::client::{Client, ClientError, ClientResult, LinkEnd, LinkRequest};
use trillo_core::content::Body;
use trillo_protocol::Presence;
use trillo_protocol::api::ChatKind;
use wasm_bindgen::prelude::*;

use crate::view::{AccountView, ChatView, MessageView, UpdateView, UserView};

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
    /// The next event on my calendar that is not over, or `null`.
    NextEvent,
    MarkRead {
        chat: String,
    },
}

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
        let answer = match serde_json::from_str::<Command>(command) {
            Err(e) => Answer {
                ok: false,
                value: None,
                error: Some(format!("comando non valido: {e}")),
                status: None,
            },
            Ok(command) => match self.run(command) {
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
            },
        };
        serde_json::to_string(&answer)
            .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"risposta non scrivibile\"}".into())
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
            Command::NextEvent => Ok(json!(
                self.client()?
                    .next_event()?
                    .map(crate::view::EventView::from)
            )),
            Command::MarkRead { chat } => {
                self.client()?.mark_read(&chat)?;
                Ok(Value::Null)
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

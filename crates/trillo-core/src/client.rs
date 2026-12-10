//! The chat engine of one device: account, MLS groups, local archive, sync.
//!
//! Everything here blocks (network, disk). The desktop app runs one
//! [`Client`] on a background thread and shows the [`Update`]s it returns.

use std::path::{Path, PathBuf};

use trillo_crypto::{
    CALL_KEY_LEN,
    files::{decrypt_file, encrypt_file},
    mls::{ClaimedKeyPackage, Commit, Identity, Incoming, Mls, MlsError},
};
use trillo_protocol::{
    Presence,
    api::{
        ChatId, ChatKind, DeviceId, Event, EventBody, MAX_BLOB_SIZE, MessageKind, RegisterRequest,
        SendMessage, UpdateMe, UploadKeyPackages, UserId,
    },
};

use crate::api::{Api, ApiError};
use crate::calendar::{self, CalendarEvent};
use crate::content::{Body, Content, EventInfo, FileRef, Rsvp};
use crate::store::{Account, ChatSummary, Message, Store, User};
use crate::time::now_ms;

/// Key packages kept on the server for others to add this device.
const KEY_PACKAGE_TARGET: u32 = 30;
/// Below this many, upload a new batch.
const KEY_PACKAGE_LOW: u32 = 10;
/// Attempts at a commit when somebody else keeps committing first.
const COMMIT_ATTEMPTS: usize = 4;
/// Events fetched per request.
const EVENTS_PAGE: u32 = 200;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error("archivio locale: {0}")]
    Store(#[from] rusqlite::Error),
    #[error(transparent)]
    Mls(#[from] MlsError),
    /// Nobody of those chosen has opened Trillo yet, so they cannot be added.
    #[error("i colleghi scelti non hanno ancora aperto Trillo")]
    NotReady,
    #[error("{0}")]
    Other(String),
}

pub type ClientResult<T> = Result<T, ClientError>;

/// Something the UI should show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The list of colleagues (names, presence) changed.
    Users,
    /// The chat list changed (new chat, new title, members, order).
    Chats,
    /// A new bubble in a chat.
    Message(Box<Message>),
    /// Reactions, votes, edits or read marks changed in a chat.
    Changed(ChatId),
    /// A colleague sent a trillo.
    Trillo { chat_id: ChatId, from: UserId },
    /// Events were planned, moved, called off or answered.
    Calendar,
}

/// Where a device keeps its files.
fn paths(dir: &Path) -> (PathBuf, PathBuf) {
    (dir.join("trillo.db"), dir.join("mls.db"))
}

pub struct Client {
    api: Api,
    store: Store,
    mls: Mls,
    account: Account,
    /// Updates found while catching up inside a commit retry, handed out
    /// by the next [`Client::sync`].
    deferred: Vec<Update>,
}

impl Client {
    /// Opens the account saved in `dir`, if this device is registered.
    pub fn open(dir: &Path) -> ClientResult<Option<Self>> {
        let (store_path, mls_path) = paths(dir);
        // A browser's private storage has no "does it exist": opening an
        // empty archive there is harmless, and it holds no account.
        #[cfg(not(target_arch = "wasm32"))]
        if !store_path.exists() {
            return Ok(None);
        }
        let store = Store::open(&store_path)?;
        let Some(account) = store.account()? else {
            return Ok(None);
        };
        let mls = Mls::open(&mls_path, identity(&account))?;
        let api = Api::new(&account.server, Some(account.token.clone()));
        Ok(Some(Self {
            api,
            store,
            mls,
            account,
            deferred: vec![],
        }))
    }

    /// Registers this device on `server` with the team code, then uploads
    /// its key packages. `dir` must not hold another account.
    pub fn register(
        dir: &Path,
        server: &str,
        team_secret: &str,
        display_name: &str,
        device_name: &str,
    ) -> ClientResult<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        std::fs::create_dir_all(dir).map_err(|e| ClientError::Other(e.to_string()))?;
        let (store_path, mls_path) = paths(dir);
        let store = Store::open(&store_path)?;
        if store.account()?.is_some() {
            return Err(ClientError::Other(
                "questo dispositivo ha già un account".into(),
            ));
        }
        let mut api = Api::new(server, None);
        let reg = api.register(
            team_secret,
            &RegisterRequest {
                display_name: display_name.to_string(),
                device_name: device_name.to_string(),
            },
        )?;
        let account = Account {
            server: api.base().to_string(),
            user_id: reg.user_id,
            device_id: reg.device_id,
            token: reg.token,
        };
        let mls = Mls::open(&mls_path, identity(&account))?;
        store.save_account(&account)?;
        let client = Self {
            api,
            store,
            mls,
            account,
            deferred: vec![],
        };
        client.upload_key_packages(KEY_PACKAGE_TARGET, true)?;
        Ok(client)
    }

    pub fn account(&self) -> &Account {
        &self.account
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    pub fn me(&self) -> &str {
        &self.account.user_id
    }

    // ---- reading the archive ---------------------------------------------

    pub fn users(&self) -> ClientResult<Vec<User>> {
        Ok(self.store.users()?)
    }

    pub fn chats(&self) -> ClientResult<Vec<ChatSummary>> {
        Ok(self.store.chats(self.me())?)
    }

    pub fn chat(&self, chat: &str) -> ClientResult<Option<ChatSummary>> {
        Ok(self.store.chat(self.me(), chat)?)
    }

    pub fn messages(
        &self,
        chat: &str,
        before_seq: Option<u64>,
        limit: u32,
    ) -> ClientResult<Vec<Message>> {
        Ok(self.store.messages(chat, before_seq, limit, self.me())?)
    }

    pub fn read_by(&self, chat: &str, seq: u64) -> ClientResult<u32> {
        Ok(self.store.read_by(chat, seq, self.me())?)
    }

    pub fn set_pinned(&self, chat: &str, pinned: bool) -> ClientResult<()> {
        Ok(self.store.set_pinned(chat, pinned)?)
    }

    pub fn set_muted(&self, chat: &str, muted: bool) -> ClientResult<()> {
        Ok(self.store.set_muted(chat, muted)?)
    }

    // ---- sync --------------------------------------------------------------

    /// Fetches and applies every event since the last sync.
    pub fn sync(&mut self) -> ClientResult<Vec<Update>> {
        let mut updates = std::mem::take(&mut self.deferred);
        let mut consumed_key_package = false;
        loop {
            let page = self.api.events(self.store.cursor()?, EVENTS_PAGE)?;
            for event in &page.events {
                if let Err(e) = self.handle(event, &mut updates, &mut consumed_key_package) {
                    tracing::warn!(seq = event.seq, "evento non applicato: {e}");
                }
                self.store.set_cursor(event.seq)?;
            }
            if !page.more {
                break;
            }
        }
        if consumed_key_package {
            self.refresh_key_packages()?;
        }
        updates.dedup();
        Ok(updates)
    }

    fn handle(
        &mut self,
        event: &Event,
        updates: &mut Vec<Update>,
        consumed_key_package: &mut bool,
    ) -> ClientResult<()> {
        let from_me = event.sender_device == self.account.device_id;
        match &event.body {
            EventBody::User { user } => {
                self.store.save_user(user)?;
                updates.push(Update::Users);
                updates.push(Update::Chats);
            }
            EventBody::Welcome {
                chat_id,
                kind,
                payload,
            } => {
                if from_me || self.mls.has_group(chat_id)? {
                    return Ok(());
                }
                *consumed_key_package = true;
                let joined = self.mls.join(payload)?;
                if &joined != chat_id {
                    self.mls.delete_group(&joined)?;
                    return Err(ClientError::Other(format!(
                        "welcome per {joined} annunciato come {chat_id}"
                    )));
                }
                self.store.save_chat(chat_id, *kind, event.at)?;
                self.sync_members(chat_id)?;
                let who = self.store.user_name(&event.sender_user);
                let text = if *kind == ChatKind::Team {
                    "Sei entrato nel gruppo di tutto il team".to_string()
                } else {
                    format!("{who} ti ha aggiunto")
                };
                self.store
                    .system_message(chat_id, event.seq, event.at, &text)?;
                updates.push(Update::Chats);
            }
            EventBody::Message {
                chat_id, payload, ..
            } => {
                if from_me || !self.mls.has_group(chat_id)? {
                    return Ok(());
                }
                match self.mls.process(chat_id, payload)? {
                    Incoming::Application { sender, data } => {
                        if sender.user_id != event.sender_user {
                            return Err(ClientError::Other(format!(
                                "mittente {} dichiarato come {}",
                                sender.user_id, event.sender_user
                            )));
                        }
                        let content = Content::from_bytes(&data).unwrap_or(Content {
                            id: format!("bad-{}", event.seq),
                            body: Body::Unsupported,
                        });
                        let new = self.store.apply(
                            chat_id,
                            &content,
                            event.seq,
                            &sender.user_id,
                            event.at,
                            false,
                        )?;
                        if content.is_calendar() {
                            updates.push(Update::Calendar);
                        }
                        if matches!(content.body, Body::Trillo) {
                            updates.push(Update::Trillo {
                                chat_id: chat_id.clone(),
                                from: sender.user_id.clone(),
                            });
                        }
                        if new {
                            if let Some(m) = self
                                .store
                                .messages(chat_id, Some(event.seq + 1), 1, self.me())?
                                .pop()
                            {
                                updates.push(Update::Message(Box::new(m)));
                            }
                        } else {
                            updates.push(Update::Changed(chat_id.clone()));
                        }
                        updates.push(Update::Chats);
                    }
                    Incoming::Commit {
                        sender,
                        added,
                        removed,
                        removed_me,
                        ..
                    } => {
                        let who = self.store.user_name(&sender.user_id);
                        let names = |ids: &[Identity]| {
                            let mut users: Vec<String> = ids
                                .iter()
                                .map(|i| self.store.user_name(&i.user_id))
                                .collect();
                            users.dedup();
                            users.join(", ")
                        };
                        if !added.is_empty() {
                            let team = self.store.chat_kind(chat_id)? == Some(ChatKind::Team);
                            let text = if team {
                                let mut users: Vec<String> = added
                                    .iter()
                                    .map(|i| self.store.user_name(&i.user_id))
                                    .collect();
                                users.dedup();
                                joined_team(&users)
                            } else {
                                format!("{who} ha aggiunto {}", names(&added))
                            };
                            self.store
                                .system_message(chat_id, event.seq, event.at, &text)?;
                        }
                        if removed_me {
                            self.store.system_message(
                                chat_id,
                                event.seq,
                                event.at,
                                &format!("{who} ti ha tolto dalla conversazione"),
                            )?;
                            self.store.set_active(chat_id, false)?;
                            self.mls.delete_group(chat_id)?;
                        } else {
                            if !removed.is_empty() {
                                self.store.system_message(
                                    chat_id,
                                    event.seq,
                                    event.at,
                                    &format!("{who} ha tolto {}", names(&removed)),
                                )?;
                            }
                            self.sync_members(chat_id)?;
                        }
                        updates.push(Update::Chats);
                    }
                    Incoming::Ignored => {}
                }
            }
        }
        Ok(())
    }

    fn sync_members(&self, chat: &str) -> ClientResult<()> {
        let mut users: Vec<UserId> = self
            .mls
            .members(chat)?
            .into_iter()
            .map(|i| i.user_id)
            .collect();
        users.sort();
        users.dedup();
        Ok(self.store.set_members(chat, &users)?)
    }

    /// Brings the colleague list up to date (the event log has it too, but
    /// this is quicker on a fresh device).
    pub fn refresh_users(&self) -> ClientResult<()> {
        for user in self.api.users()? {
            self.store.save_user(&user)?;
        }
        Ok(())
    }

    /// Tops up this device's key packages on the server.
    pub fn refresh_key_packages(&self) -> ClientResult<()> {
        let remaining = self.api.key_package_count()?.remaining;
        if remaining < KEY_PACKAGE_LOW {
            self.upload_key_packages(KEY_PACKAGE_TARGET - remaining, false)?;
        }
        Ok(())
    }

    fn upload_key_packages(&self, count: u32, last_resort: bool) -> ClientResult<()> {
        let packages = self.mls.key_packages(count as usize, last_resort)?;
        self.api.upload_key_packages(&UploadKeyPackages {
            key_packages: packages.one_time,
            last_resort: packages.last_resort,
        })?;
        Ok(())
    }

    // ---- conversations -----------------------------------------------------

    /// The direct chat with a colleague, created if needed.
    pub fn open_direct(&mut self, other: &str) -> ClientResult<ChatId> {
        if let Some(chat) = self.store.direct_chat_with(self.me(), other)? {
            return Ok(chat);
        }
        self.create_chat(ChatKind::Direct, &[other.to_string()], None)
    }

    /// Creates a chat with these colleagues (not counting me).
    pub fn create_chat(
        &mut self,
        kind: ChatKind,
        members: &[UserId],
        title: Option<&str>,
    ) -> ClientResult<ChatId> {
        let info = self.api.create_chat(kind)?;
        let chat = info.chat_id;
        self.mls.create_group(&chat)?;
        self.store.save_chat(&chat, kind, now_ms())?;
        self.sync_members(&chat)?;
        if !members.is_empty() {
            self.add_members(&chat, members)?;
        }
        if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
            self.send(
                &chat,
                Body::ChatMeta {
                    title: title.trim().to_string(),
                    avatar: None,
                },
            )?;
        }
        Ok(chat)
    }

    /// Adds colleagues to a chat (all their devices).
    pub fn add_members(&mut self, chat: &str, users: &[UserId]) -> ClientResult<()> {
        let users: Vec<UserId> = users
            .iter()
            .filter(|u| u.as_str() != self.me())
            .cloned()
            .collect();
        if users.is_empty() {
            return Ok(());
        }
        let seq = self.commit(chat, |client| {
            // After a retry somebody else may have added them already.
            let present: Vec<UserId> = client
                .mls
                .members(chat)?
                .into_iter()
                .map(|i| i.user_id)
                .collect();
            let missing: Vec<UserId> = users
                .iter()
                .filter(|u| !present.contains(u))
                .cloned()
                .collect();
            if missing.is_empty() {
                return Ok(None);
            }
            let claimed = client.api.claim_key_packages(missing)?;
            if claimed.packages.is_empty() {
                return Err(ClientError::NotReady);
            }
            let packages: Vec<ClaimedKeyPackage> = claimed
                .packages
                .iter()
                .map(|p| ClaimedKeyPackage {
                    identity: Identity::new(&p.user_id, &p.device_id),
                    key_package: p.key_package.clone(),
                })
                .collect();
            let commit = client.mls.add_members(chat, &packages)?;
            let welcome_to: Vec<DeviceId> = claimed
                .packages
                .iter()
                .map(|p| p.device_id.clone())
                .collect();
            let mut added: Vec<UserId> =
                claimed.packages.iter().map(|p| p.user_id.clone()).collect();
            added.dedup();
            Ok(Some((commit, welcome_to, added, vec![])))
        })?;
        if let Some(seq) = seq {
            let present: Vec<UserId> = self
                .mls
                .members(chat)?
                .into_iter()
                .map(|i| i.user_id)
                .collect();
            let names: Vec<String> = users
                .iter()
                .filter(|u| present.contains(u))
                .map(|u| self.store.user_name(u))
                .collect();
            let team = self.store.chat_kind(chat)? == Some(ChatKind::Team);
            let text = if team {
                joined_team(&names)
            } else {
                format!("Hai aggiunto {}", names.join(", "))
            };
            self.store.system_message(chat, seq, now_ms(), &text)?;
            // Whoever joins late never saw the group's name: say it again
            // (the archive ignores a name it already has).
            let title = self.store.raw_title(chat)?;
            if self.store.chat_kind(chat)? == Some(ChatKind::Group) && !title.is_empty() {
                self.send(
                    chat,
                    Body::ChatMeta {
                        title,
                        avatar: None,
                    },
                )?;
            }
        }
        Ok(())
    }

    /// Makes sure this device is in the team chat and that everybody who
    /// has opened Trillo is too. The first person on a server creates it;
    /// afterwards every member's client adds newcomers as they show up
    /// (whoever commits first wins, the others find them already there).
    /// So the team shares MLS keys, and a call key, without a passphrase.
    /// Returns whether the chat list changed.
    pub fn ensure_team(&mut self) -> ClientResult<bool> {
        let (team, created) = match self.store.team_chat()? {
            Some(team) => (team, false),
            None => match self.create_chat(ChatKind::Team, &[], None) {
                Ok(team) => (team, true),
                // Somebody else's: their client will add this device.
                Err(ClientError::Api(ApiError::Status { status: 409, .. })) => return Ok(false),
                Err(e) => return Err(e),
            },
        };
        let present: Vec<UserId> = self
            .mls
            .members(&team)?
            .into_iter()
            .map(|i| i.user_id)
            .collect();
        let missing: Vec<UserId> = self
            .store
            .users()?
            .into_iter()
            .map(|u| u.id)
            .filter(|u| u.as_str() != self.me() && !present.contains(u))
            .collect();
        if missing.is_empty() {
            return Ok(created);
        }
        match self.add_members(&team, &missing) {
            Ok(()) => Ok(true),
            // Registered but not started yet: their first start announces
            // them again.
            Err(ClientError::NotReady) => Ok(created),
            Err(e) => Err(e),
        }
    }

    /// Removes colleagues (all their devices) from a chat.
    pub fn remove_members(&mut self, chat: &str, users: &[UserId]) -> ClientResult<()> {
        let seq = self.commit(chat, |client| {
            let devices: Vec<Identity> = client
                .mls
                .members(chat)?
                .into_iter()
                .filter(|i| users.contains(&i.user_id))
                .collect();
            Ok(client
                .mls
                .remove_members(chat, &devices)?
                .map(|c| (c, vec![], vec![], users.to_vec())))
        })?;
        if let Some(seq) = seq {
            let names: Vec<String> = users.iter().map(|u| self.store.user_name(u)).collect();
            self.store.system_message(
                chat,
                seq,
                now_ms(),
                &format!("Hai tolto {}", names.join(", ")),
            )?;
        }
        Ok(())
    }

    /// Builds, sends and applies a commit, retrying when someone else
    /// changed the group first.
    fn commit(
        &mut self,
        chat: &str,
        build: impl Fn(&Self) -> ClientResult<Option<(Commit, Vec<DeviceId>, Vec<UserId>, Vec<UserId>)>>,
    ) -> ClientResult<Option<u64>> {
        for attempt in 0..COMMIT_ATTEMPTS {
            let Some((commit, welcome_to, add, remove)) = build(self)? else {
                return Ok(None);
            };
            let sent = self.api.send(
                chat,
                &SendMessage {
                    kind: MessageKind::Commit,
                    epoch: commit.epoch,
                    payload: commit.commit,
                    welcome: commit.welcome,
                    welcome_to,
                    add_members: add,
                    remove_members: remove,
                },
            );
            match sent {
                Ok(sent) => {
                    self.mls.merge_pending(chat)?;
                    self.sync_members(chat)?;
                    return Ok(Some(sent.seq));
                }
                Err(e) if e.status() == Some(409) && attempt + 1 < COMMIT_ATTEMPTS => {
                    self.mls.discard_pending(chat)?;
                    let caught_up = self.sync()?;
                    self.deferred.extend(caught_up);
                }
                Err(e) => {
                    self.mls.discard_pending(chat)?;
                    return Err(e.into());
                }
            }
        }
        Err(ClientError::Other(
            "la conversazione cambia troppo spesso: riprova".into(),
        ))
    }

    // ---- messages ------------------------------------------------------------

    /// Sends a message to a chat and stores it.
    pub fn send(&mut self, chat: &str, body: Body) -> ClientResult<Content> {
        let content = Content::new(body);
        let payload = self.mls.encrypt(chat, &content.to_bytes())?;
        let sent = self.api.send(
            chat,
            &SendMessage {
                kind: MessageKind::Application,
                epoch: self.mls.epoch(chat)?,
                payload,
                welcome: None,
                welcome_to: vec![],
                add_members: vec![],
                remove_members: vec![],
            },
        )?;
        let me = self.me().to_string();
        self.store
            .apply(chat, &content, sent.seq, &me, now_ms(), true)?;
        Ok(content)
    }

    // ---- calendar ----------------------------------------------------------

    /// Events overlapping `from..to` (milliseconds since the epoch).
    pub fn events_between(&self, from_ms: i64, to_ms: i64) -> ClientResult<Vec<CalendarEvent>> {
        Ok(self.store.events_between(from_ms, to_ms)?)
    }

    pub fn event(&self, chat: &str, id: &str) -> ClientResult<Option<CalendarEvent>> {
        Ok(self.store.event(chat, id)?)
    }

    /// My next meeting that has not ended yet.
    pub fn next_event(&self) -> ClientResult<Option<CalendarEvent>> {
        Ok(self.store.next_event(now_ms(), self.me())?)
    }

    /// Plans an event for the members of `chat`.
    pub fn plan_event(&mut self, chat: &str, info: EventInfo) -> ClientResult<Content> {
        if !calendar::valid(&info) {
            return Err(ClientError::Other(
                "controlla titolo, giorno e orari".into(),
            ));
        }
        self.send(chat, Body::Event(info))
    }

    /// New details for an event I planned.
    pub fn move_event(&mut self, chat: &str, event: &str, info: EventInfo) -> ClientResult<()> {
        if !calendar::valid(&info) {
            return Err(ClientError::Other(
                "controlla titolo, giorno e orari".into(),
            ));
        }
        self.send(
            chat,
            Body::EventUpdate {
                event: event.to_string(),
                info,
            },
        )?;
        Ok(())
    }

    pub fn cancel_event(&mut self, chat: &str, event: &str) -> ClientResult<()> {
        self.send(
            chat,
            Body::EventCancel {
                event: event.to_string(),
            },
        )?;
        Ok(())
    }

    pub fn answer_event(&mut self, chat: &str, event: &str, answer: Rsvp) -> ClientResult<()> {
        self.send(
            chat,
            Body::Rsvp {
                event: event.to_string(),
                answer,
            },
        )?;
        Ok(())
    }

    pub fn send_text(&mut self, chat: &str, text: &str) -> ClientResult<Content> {
        self.send(
            chat,
            Body::Text {
                text: text.to_string(),
                reply_to: None,
                forwarded_from: None,
            },
        )
    }

    /// Encrypts and uploads a file, and returns the reference to put in a
    /// message (file, voice message, photo).
    pub fn upload(&self, name: &str, mime: &str, bytes: &[u8]) -> ClientResult<FileRef> {
        if bytes.len() > MAX_BLOB_SIZE - 64 {
            return Err(ClientError::Other(format!(
                "il file supera {} MB",
                MAX_BLOB_SIZE / (1024 * 1024)
            )));
        }
        let (key, sealed) = encrypt_file(bytes);
        let uploaded = self.api.upload_blob(&sealed)?;
        Ok(FileRef {
            blob: uploaded.blob_id,
            key: key.to_vec(),
            name: name.to_string(),
            size: bytes.len() as u64,
            mime: mime.to_string(),
        })
    }

    /// Downloads and decrypts a shared file.
    pub fn download(&self, file: &FileRef) -> ClientResult<Vec<u8>> {
        let sealed = self.api.download_blob(&file.blob)?;
        let key: [u8; 32] = file
            .key
            .as_slice()
            .try_into()
            .map_err(|_| ClientError::Other("chiave del file non valida".into()))?;
        decrypt_file(&key, &sealed).map_err(|e| ClientError::Other(e.to_string()))
    }

    /// Marks a chat as read here and tells the others how far I read.
    pub fn mark_read(&mut self, chat: &str) -> ClientResult<()> {
        let had_unread = self
            .store
            .chat(self.me(), chat)?
            .is_some_and(|c| c.unread > 0 || c.trillo);
        self.store.mark_read(chat)?;
        if !had_unread {
            return Ok(());
        }
        let last_from_others = self
            .store
            .messages(chat, None, 50, self.me())?
            .into_iter()
            .rev()
            .find(|m| m.sender != self.me() && !m.sender.is_empty());
        if let Some(m) = last_from_others {
            self.send(
                chat,
                Body::Read {
                    up_to: m.content.id,
                },
            )?;
        }
        Ok(())
    }

    /// Changes my presence and status line.
    pub fn set_presence(&self, presence: Presence, status: Option<String>) -> ClientResult<()> {
        let me = self.api.update_me(&UpdateMe {
            presence: Some(presence),
            status_text: status,
            ..Default::default()
        })?;
        self.store.save_user(&me)?;
        Ok(())
    }

    /// The end-to-end key for a call in this chat.
    pub fn call_key(&self, chat: &str) -> ClientResult<[u8; CALL_KEY_LEN]> {
        Ok(self.mls.call_key(chat, chat)?)
    }

    /// Everything needed to join the call of a chat: the media server, a
    /// token for its room, and the end-to-end key only members know.
    pub fn join_call(&self, chat: &str) -> ClientResult<CallTicket> {
        let token = self.api.call_token(chat)?;
        Ok(CallTicket {
            url: token.url,
            token: token.token,
            key: self.call_key(chat)?,
        })
    }
}

/// See [`Client::join_call`].
#[derive(Clone, PartialEq, Eq)]
pub struct CallTicket {
    pub url: String,
    pub token: String,
    pub key: [u8; CALL_KEY_LEN],
}

impl std::fmt::Debug for CallTicket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallTicket")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// "Marco è entrato nel team", "Marco e Luca sono entrati nel team".
fn joined_team(names: &[String]) -> String {
    match names {
        [] => "Il team è cambiato".into(),
        [one] => format!("{one} è entrato nel team"),
        [rest @ .., last] => format!("{} e {last} sono entrati nel team", rest.join(", ")),
    }
}

fn identity(account: &Account) -> Identity {
    Identity::new(&account.user_id, &account.device_id)
}

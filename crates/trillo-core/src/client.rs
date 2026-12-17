//! The chat engine of one device: account, MLS groups, local archive, sync.
//!
//! Everything here blocks (network, disk). The desktop app runs one
//! [`Client`] on a background thread and shows the [`Update`]s it returns.

use std::path::{Path, PathBuf};

use trillo_crypto::{
    CALL_KEY_LEN,
    files::{decrypt_file, encrypt_file, seal},
    link::{LinkCode, LinkSecret, claim_hash, new_claim_secret},
    mls::{ClaimedKeyPackage, Commit, Identity, Incoming, Mls, MlsError},
};
use trillo_protocol::{
    Presence,
    api::{
        ChatId, ChatKind, ClaimLink, DeviceId, DeviceInfo, Event, EventBody, LinkOutcome,
        LinkStatus, MAX_BLOB_SIZE, MAX_PUSH_MUTED, MessageKind, MyChat, PushSubscription,
        RegisterRequest, SendMessage, UpdateMe, UploadKeyPackages, UserId,
    },
};

use crate::api::{Api, ApiError};
use crate::calendar::{self, CalendarEvent};
use crate::content::{Body, Content, EventInfo, FileRef, Rsvp};
use crate::history::{History, HistorySize};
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
    /// A trillo inside the minute after the last one in the same chat.
    #[error("aspetta ancora {0} secondi prima del prossimo trillo")]
    TrilloTooSoon(u32),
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
    /// A call started, or somebody told they left one: the call history
    /// changed.
    Calls,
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
    /// My list of devices may have changed since the conversations were
    /// last checked against it: see [`Client::sync_devices`].
    devices_changed: bool,
    /// The messages up to this event came with the history another device
    /// handed over: received again, they are not applied twice.
    history_through: u64,
    /// The server's list of my chats is worth a look (who created each,
    /// groups deleted while this device ran an older Trillo).
    chats_stale: bool,
    /// Colleagues who left a group: as one who stays, this device takes
    /// their devices out of its MLS group (see [`Client::sync`]).
    leaving: Vec<(ChatId, UserId)>,
    /// Files colleagues asked for again, to answer after the sync.
    asks: Vec<FileAsk>,
    /// Files uploaded for a chat and not sent yet: the message that
    /// carries them needs no new share (see [`Client::send`]).
    fresh: std::collections::HashSet<String>,
    /// The copy of every file this computer keeps (none on a phone).
    #[cfg(not(target_arch = "wasm32"))]
    keep: Option<crate::files::Keep>,
}

/// A colleague's device asking for a file gone from the server.
struct FileAsk {
    chat: ChatId,
    blob: String,
    device: DeviceId,
    anyone: bool,
}

/// What a file no longer on the server says, while it is asked for.
pub const FILE_GONE: &str = "il file non è più sul server: l'ho chiesto ai colleghi che lo hanno, riprova tra qualche minuto";

/// The note with the month of the last backup of the chats.
#[cfg(not(target_arch = "wasm32"))]
const CHAT_BACKUP_NOTE: &str = "chat_backup_month";

/// How long before asking for the same file again, then the times asked.
const ASK_AGAIN_MS: i64 = 60 * 60 * 1000;
const ASK_TIMES: u32 = 5;

/// Where a newly linked device keeps the key of the history it waits for.
const HISTORY_KEY_NOTE: &str = "history_key";
/// Shorter and shorter copies to try when the whole history is too big to
/// travel: this many messages per conversation, the latest ones.
const HISTORY_SIZES: [Option<u32>; 4] = [None, Some(5000), Some(1000), Some(200)];

/// A request to link one more device, as the device that opened it keeps
/// it while its QR code is on screen.
pub struct LinkOffer {
    pub link_id: String,
    /// Milliseconds since 1970: after this the code is no good.
    pub expires_at: i64,
    secret: LinkSecret,
}

impl LinkOffer {
    /// What the QR code carries after `#collega=`.
    pub fn code(&self) -> String {
        LinkCode {
            link_id: self.link_id.clone(),
            secret: self.secret.clone(),
        }
        .encode()
    }

    /// The address the QR code opens on `server`. The part after `#` stays
    /// in the phone's browser: the server never sees the secret.
    pub fn address(&self, server: &str) -> String {
        format!("{}/#collega={}", server.trim_end_matches('/'), self.code())
    }
}

impl std::fmt::Debug for LinkOffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkOffer")
            .field("link_id", &self.link_id)
            .finish_non_exhaustive()
    }
}

/// Where a [`LinkOffer`] stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkProgress {
    /// Nobody scanned the code yet.
    Waiting,
    /// A device that read the code asks to come in. Both screens show
    /// `code`: the person checks they match before saying yes.
    Asked {
        device_name: String,
        code: String,
    },
    /// Somebody asks without having read the code: not to be accepted.
    Forged,
    Confirmed,
    Refused,
}

/// The other side: a device asking to be linked, from the moment it read
/// the code to the moment it has its account.
pub struct LinkRequest {
    api: Api,
    link_id: String,
    claim_secret: Vec<u8>,
    code: String,
    history_key: [u8; 32],
}

/// What [`LinkRequest::collect`] found.
pub enum LinkEnd {
    /// Not answered yet: ask again in a moment.
    Waiting,
    Refused,
    Linked(Box<Client>),
}

impl LinkRequest {
    /// Claims the request of a code read from the QR (the text after
    /// `#collega=`) on `server`.
    pub fn begin(server: &str, code: &str, device_name: &str) -> ClientResult<Self> {
        let parsed = LinkCode::parse(code)
            .ok_or_else(|| ClientError::Other("codice non valido: inquadralo di nuovo".into()))?;
        let device_name = device_name.trim();
        let claim_secret = new_claim_secret().to_vec();
        let hash = claim_hash(&claim_secret);
        let api = Api::new(server, None);
        api.claim_link(
            &parsed.link_id,
            &ClaimLink {
                device_name: device_name.to_string(),
                proof: parsed.secret.proof(&parsed.link_id, &hash, device_name),
                claim_hash: hash.clone(),
            },
        )?;
        Ok(Self {
            api,
            code: parsed.secret.code(&parsed.link_id, &hash),
            history_key: parsed.secret.history_key(),
            link_id: parsed.link_id,
            claim_secret,
        })
    }

    /// The six digits to compare with the ones on the computer.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Asks whether the computer said yes; if so, sets this device up in
    /// `dir`, which must not hold another account.
    pub fn collect(&self, dir: &Path) -> ClientResult<LinkEnd> {
        match self.api.collect_link(&self.link_id, &self.claim_secret)? {
            LinkOutcome::Pending => Ok(LinkEnd::Waiting),
            LinkOutcome::Refused => Ok(LinkEnd::Refused),
            LinkOutcome::Ready {
                user_id,
                device_id,
                token,
            } => {
                let account = Account {
                    server: self.api.base().to_string(),
                    user_id,
                    device_id,
                    token,
                };
                let client = Client::set_up(dir, account)?;
                // The computer is about to leave the history: until this
                // device took it or gave up, it does not read the events.
                client.store.set_note(HISTORY_KEY_NOTE, &self.history_key)?;
                Ok(LinkEnd::Linked(Box::new(client)))
            }
        }
    }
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
        let history_through = store.history_through()?;
        Ok(Some(Self {
            api,
            store,
            mls,
            account,
            deferred: vec![],
            // Something may have been left half done at the last exit.
            devices_changed: true,
            history_through,
            chats_stale: true,
            leaving: vec![],
            asks: vec![],
            fresh: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            keep: None,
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
        if Self::has_account(dir)? {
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
        Self::set_up(
            dir,
            Account {
                server: api.base().to_string(),
                user_id: reg.user_id,
                device_id: reg.device_id,
                token: reg.token,
            },
        )
    }

    fn has_account(dir: &Path) -> ClientResult<bool> {
        #[cfg(not(target_arch = "wasm32"))]
        std::fs::create_dir_all(dir).map_err(|e| ClientError::Other(e.to_string()))?;
        Ok(Store::open(&paths(dir).0)?.account()?.is_some())
    }

    /// Saves an account the server just gave to this device and uploads
    /// its key packages, so that it can be added to conversations.
    fn set_up(dir: &Path, account: Account) -> ClientResult<Self> {
        if Self::has_account(dir)? {
            return Err(ClientError::Other(
                "questo dispositivo ha già un account".into(),
            ));
        }
        let (store_path, mls_path) = paths(dir);
        let store = Store::open(&store_path)?;
        let mls = Mls::open(&mls_path, identity(&account))?;
        store.save_account(&account)?;
        let client = Self {
            api: Api::new(&account.server, Some(account.token.clone())),
            store,
            mls,
            account,
            deferred: vec![],
            devices_changed: false,
            history_through: 0,
            chats_stale: true,
            leaving: vec![],
            asks: vec![],
            fresh: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            keep: None,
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

    /// The chat list, without the chats deleted for me (archived ones are
    /// in it, marked).
    pub fn chats(&self) -> ClientResult<Vec<ChatSummary>> {
        let mut chats = self.store.chats(self.me())?;
        chats.retain(|c| !c.hidden);
        Ok(chats)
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

    /// One message by its id.
    pub fn message(&self, chat: &str, id: &str) -> ClientResult<Option<Message>> {
        Ok(self.store.message(chat, id, self.me())?)
    }

    /// The newest messages across `chats`, newest first (see
    /// [`Store::recent`]).
    pub fn recent(
        &self,
        chats: &[String],
        since_ms: i64,
        before: Option<(i64, u64)>,
        limit: u32,
    ) -> ClientResult<Vec<Message>> {
        Ok(self
            .store
            .recent(chats, since_ms, before, limit, self.me())?)
    }

    /// Messages of `chats` that may hold all of `words` (see
    /// [`Store::search`]).
    pub fn search(
        &self,
        chats: &[String],
        words: &[String],
        limit: u32,
    ) -> ClientResult<Vec<Message>> {
        Ok(self.store.search(chats, words, limit, self.me())?)
    }

    /// Every file shared in a chat, newest first.
    pub fn files(&self, chat: &str) -> ClientResult<Vec<Message>> {
        Ok(self.store.files(chat)?)
    }

    /// How many messages of a chat come at or after `seq`.
    pub fn messages_from(&self, chat: &str, seq: u64) -> ClientResult<u32> {
        Ok(self.store.messages_from(chat, seq)?)
    }

    /// The calls started in my chats, newest first.
    pub fn calls(&self, limit: u32) -> ClientResult<Vec<crate::store::CallRecord>> {
        Ok(self.store.calls(limit)?)
    }

    /// Milliseconds before I may send the next trillo in `chat` (0: now).
    pub fn trillo_wait_ms(&self, chat: &str) -> ClientResult<i64> {
        let last = self.store.last_trillo_at(chat, self.me())?;
        Ok(crate::trillo::wait_left_ms(last, now_ms()))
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

    // ---- notifications (a phone's web push) -----------------------------

    /// The key this device's browser subscribes to notifications with.
    pub fn push_key(&self) -> ClientResult<String> {
        Ok(self.api.push_key()?.key)
    }

    /// Tells the server where this device wants its notifications (what
    /// the browser's `PushManager.subscribe` gave), with the chats silenced
    /// here: the server sends none for those. To be called again whenever
    /// a chat is silenced or not any more.
    pub fn subscribe_push(&self, endpoint: &str, p256dh: &str, auth: &str) -> ClientResult<()> {
        let muted = self
            .chats()?
            .into_iter()
            .filter(|chat| chat.muted)
            .map(|chat| chat.id)
            .take(MAX_PUSH_MUTED)
            .collect();
        Ok(self.api.subscribe_push(&PushSubscription {
            endpoint: endpoint.to_string(),
            p256dh: p256dh.to_string(),
            auth: auth.to_string(),
            muted,
        })?)
    }

    pub fn unsubscribe_push(&self) -> ClientResult<()> {
        Ok(self.api.unsubscribe_push()?)
    }

    // ---- sync --------------------------------------------------------------

    /// Fetches and applies every event since the last sync.
    pub fn sync(&mut self) -> ClientResult<Vec<Update>> {
        if self.awaits_history()? {
            // First the history, then the events that follow it.
            return Ok(vec![]);
        }
        let mut updates = std::mem::take(&mut self.deferred);
        updates.extend(self.pull()?);
        if std::mem::take(&mut self.chats_stale) {
            match self.refresh_chats() {
                Ok(true) => updates.push(Update::Chats),
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!("elenco delle chat non controllato: {e}");
                    self.chats_stale = true;
                }
            }
        }
        if !self.leaving.is_empty() {
            self.take_out_who_left();
            updates.append(&mut self.deferred);
        }
        if std::mem::take(&mut self.devices_changed) {
            match self.sync_devices() {
                Ok(true) => updates.push(Update::Chats),
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!("dispositivi non allineati: {e}");
                    self.devices_changed = true;
                }
            }
            updates.append(&mut self.deferred);
        }
        if !self.asks.is_empty() {
            self.answer_asks();
        }
        updates.dedup();
        Ok(updates)
    }

    /// The events since the last time, applied; nothing is sent besides
    /// fresh key packages.
    fn pull(&mut self) -> ClientResult<Vec<Update>> {
        let mut updates = vec![];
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
                if user.user_id == self.account.user_id {
                    // Also when the list is the one already known: a new
                    // device is listed before its key packages are there,
                    // and this may be the news that now they are.
                    self.devices_changed = true;
                }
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
                // Who created it: the server says.
                self.chats_stale = true;
                // Let in by another device of mine: I was in this chat
                // already, there is nothing to tell.
                if event.sender_user != self.account.user_id {
                    let who = self.store.user_name(&event.sender_user);
                    let text = if *kind == ChatKind::Team {
                        "Sei entrato nel gruppo di tutto il team".to_string()
                    } else {
                        format!("{who} ti ha aggiunto")
                    };
                    self.store
                        .system_message(chat_id, event.seq, event.at, &text)?;
                }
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
                        if event.seq <= self.history_through {
                            // It came with the history already.
                            return Ok(());
                        }
                        // Sent from another device of mine: it is mine here too.
                        let mine = sender.user_id == self.account.user_id;
                        let previous_trillo = if matches!(content.body, Body::Trillo) {
                            self.store.last_trillo_at(chat_id, &sender.user_id)?
                        } else {
                            None
                        };
                        let new = self.store.apply(
                            chat_id,
                            &content,
                            event.seq,
                            &sender.user_id,
                            event.at,
                            mine,
                        )?;
                        self.store
                            .register_files(chat_id, &content, &sender.user_id, event.at)?;
                        if let Body::FileWanted { blob, anyone } = &content.body {
                            self.asks.push(FileAsk {
                                chat: chat_id.clone(),
                                blob: blob.clone(),
                                device: event.sender_device.clone(),
                                anyone: *anyone,
                            });
                        }
                        if mine && matches!(content.body, Body::Read { .. }) {
                            // Read there, read here.
                            self.store.mark_read(chat_id)?;
                        }
                        if content.is_calendar() {
                            updates.push(Update::Calendar);
                        }
                        if matches!(content.body, Body::Call { .. } | Body::CallLeft { .. }) {
                            updates.push(Update::Calls);
                        }
                        if matches!(content.body, Body::Trillo)
                            && !mine
                            && crate::trillo::rings_again(previous_trillo, event.at)
                        {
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
                        // A commit moves devices; the chat tells of people.
                        // One more phone of somebody who was there, or one
                        // less of somebody who stays, is not news.
                        let before = self.store.members(chat_id)?;
                        let after: Vec<UserId> = if removed_me {
                            vec![]
                        } else {
                            self.mls
                                .members(chat_id)?
                                .into_iter()
                                .map(|i| i.user_id)
                                .collect()
                        };
                        let people = |ids: &[Identity], skip: &[UserId]| {
                            let mut users: Vec<&UserId> = ids
                                .iter()
                                .map(|i| &i.user_id)
                                .filter(|u| !skip.contains(u))
                                .collect();
                            users.sort();
                            users.dedup();
                            users
                                .into_iter()
                                .map(|u| self.store.user_name(u))
                                .collect::<Vec<String>>()
                        };
                        for i in &added {
                            // Back in after leaving.
                            self.store.forget_left(chat_id, &i.user_id)?;
                        }
                        let added = people(&added, &before);
                        // Who left on their own was told of already.
                        let mut quiet = vec![];
                        for i in &removed {
                            if self.store.has_left(chat_id, &i.user_id)? {
                                self.store.forget_left(chat_id, &i.user_id)?;
                                quiet.push(i.user_id.clone());
                            }
                        }
                        quiet.extend(after.iter().cloned());
                        let removed = people(&removed, &quiet);
                        if !added.is_empty() {
                            let team = self.store.chat_kind(chat_id)? == Some(ChatKind::Team);
                            let text = if team {
                                joined_team(&added)
                            } else {
                                format!("{who} ha aggiunto {}", added.join(", "))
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
                                    &format!("{who} ha tolto {}", removed.join(", ")),
                                )?;
                            }
                            self.sync_members(chat_id)?;
                        }
                        updates.push(Update::Chats);
                    }
                    Incoming::Ignored => {}
                }
            }
            EventBody::Left { chat_id } => {
                if self.store.chat_kind(chat_id)?.is_none() {
                    return Ok(());
                }
                if event.sender_user == self.account.user_id {
                    // I left, from this device or another of mine.
                    self.drop_chat(chat_id, true)?;
                } else {
                    let who = self.store.user_name(&event.sender_user);
                    self.store
                        .note_left(chat_id, &event.sender_user, event.seq)?;
                    self.store.system_message(
                        chat_id,
                        event.seq,
                        event.at,
                        &format!("{who} è uscito dal gruppo"),
                    )?;
                    self.sync_members(chat_id)?;
                    let entry = (chat_id.clone(), event.sender_user.clone());
                    if !self.leaving.contains(&entry) {
                        self.leaving.push(entry);
                    }
                }
                updates.push(Update::Chats);
            }
            EventBody::ChatDeleted { chat_id } => {
                if self.store.chat_kind(chat_id)?.is_none() {
                    return Ok(());
                }
                let mine = event.sender_user == self.account.user_id;
                self.drop_chat(chat_id, mine)?;
                if !mine {
                    let who = self.store.user_name(&event.sender_user);
                    self.store.set_gone(chat_id)?;
                    self.store.system_message(
                        chat_id,
                        event.seq,
                        event.at,
                        &format!("{who} ha eliminato il gruppo"),
                    )?;
                }
                updates.push(Update::Chats);
            }
            EventBody::MyChat {
                chat_id,
                archived,
                cleared_through,
                hidden,
            } => {
                if self.store.chat_kind(chat_id)?.is_none() {
                    return Ok(());
                }
                if let Some(through) = cleared_through {
                    self.store.clear_chat(chat_id, *through)?;
                    self.store.set_hidden(chat_id, true)?;
                }
                if let Some(archived) = archived {
                    self.store.set_archived(chat_id, *archived)?;
                }
                if let Some(id) = hidden {
                    self.store.hide_message(chat_id, id)?;
                    updates.push(Update::Changed(chat_id.clone()));
                }
                updates.push(Update::Chats);
            }
        }
        Ok(())
    }

    /// Nothing of a chat stays on this device: its messages go, its MLS
    /// group goes, and (`hide`) it leaves the list too.
    fn drop_chat(&mut self, chat: &str, hide: bool) -> ClientResult<()> {
        self.store.clear_chat(chat, u64::MAX)?;
        self.store.set_active(chat, false)?;
        if hide {
            self.store.set_hidden(chat, true)?;
        }
        if self.mls.has_group(chat)? {
            self.mls.delete_group(chat)?;
        }
        self.leaving.retain(|(c, _)| c != chat);
        Ok(())
    }

    /// Takes the devices of colleagues who left out of the MLS groups. Any
    /// member who stays may do it and the first wins: the others find
    /// nothing left to remove.
    fn take_out_who_left(&mut self) {
        for (chat, user) in std::mem::take(&mut self.leaving) {
            let done = self.commit(&chat, |client| {
                if !client.mls.has_group(&chat)? {
                    return Ok(None);
                }
                let devices: Vec<Identity> = client
                    .mls
                    .members(&chat)?
                    .into_iter()
                    .filter(|i| i.user_id == user)
                    .collect();
                Ok(client
                    .mls
                    .remove_members(&chat, &devices)?
                    .map(|c| (c, vec![], vec![], vec![user.clone()])))
            });
            if done.is_ok() {
                // Out of the group now: nothing more to remember.
                let _ = self.store.forget_left(&chat, &user);
            }
            if let Err(e) = done {
                tracing::warn!(chat, "uscita di {user} non ancora registrata: {e}");
                if !matches!(e, ClientError::Api(ApiError::Status { .. })) {
                    self.leaving.push((chat, user));
                }
            }
        }
    }

    /// Learns from the server who created each chat; a group it no longer
    /// lists while this device is still inside was deleted while an older
    /// Trillo ran here, which could not hear of it. True if the list changed.
    pub fn refresh_chats(&mut self) -> ClientResult<bool> {
        let listed = self.api.chats()?;
        for info in &listed {
            if let Some(owner) = &info.created_by {
                self.store.set_owner(&info.chat_id, owner)?;
            }
        }
        let mut changed = false;
        for chat in self.store.chats(self.me())? {
            if chat.kind == ChatKind::Group
                && chat.active
                && !listed.iter().any(|i| i.chat_id == chat.id)
                && self.mls.has_group(&chat.id)?
            {
                self.drop_chat(&chat.id, false)?;
                self.store.set_gone(&chat.id)?;
                self.store.system_message(
                    &chat.id,
                    self.store.cursor()?,
                    now_ms(),
                    "Il gruppo è stato eliminato",
                )?;
                changed = true;
            }
        }
        Ok(changed)
    }

    // ---- archive and delete --------------------------------------------------

    /// Archives a chat, or brings it back among the others, here and on my
    /// other devices.
    pub fn set_archived(&self, chat: &str, archived: bool) -> ClientResult<()> {
        self.store.set_archived(chat, archived)?;
        let told = self.api.my_chat(
            chat,
            &MyChat {
                archived: Some(archived),
                ..MyChat::default()
            },
        );
        if let Err(e) = told {
            tracing::warn!(chat, "archiviata solo qui: {e}");
        }
        Ok(())
    }

    /// "Elimina per me" on one message, mine or somebody else's: it goes
    /// away here and on my other devices; the others still see it.
    pub fn hide_message(&self, chat: &str, id: &str) -> ClientResult<()> {
        self.store.hide_message(chat, id)?;
        let told = self.api.my_chat(
            chat,
            &MyChat {
                hidden: Some(id.to_string()),
                ..MyChat::default()
            },
        );
        if let Err(e) = told {
            tracing::warn!(chat, "messaggio eliminato solo qui: {e}");
        }
        Ok(())
    }

    /// "Elimina per me". A group still going is left (the others see that
    /// I left); a chat for two, or a group that is over, is emptied and
    /// hidden on all my devices, and comes back if somebody writes.
    pub fn delete_for_me(&mut self, chat: &str) -> ClientResult<()> {
        let Some(summary) = self.store.chat(self.me(), chat)? else {
            return Ok(());
        };
        if summary.kind == ChatKind::Team && summary.active {
            return Err(ClientError::Other(
                "il gruppo del team non si può eliminare".into(),
            ));
        }
        if summary.kind == ChatKind::Group && summary.active {
            self.api.leave_chat(chat)?;
            return self.drop_chat(chat, true);
        }
        let through = self.store.cursor()?;
        self.store.clear_chat(chat, through)?;
        self.store.set_hidden(chat, true)?;
        let told = self.api.my_chat(
            chat,
            &MyChat {
                cleared_through: Some(through),
                ..MyChat::default()
            },
        );
        if let Err(e) = told {
            tracing::warn!(chat, "eliminata solo qui: {e}");
        }
        Ok(())
    }

    /// Whether I may delete this group for everyone: I created it.
    pub fn may_delete_for_everyone(&self, chat: &ChatSummary) -> bool {
        chat.kind == ChatKind::Group && chat.active && chat.owner.as_deref() == Some(self.me())
    }

    /// "Elimina il gruppo per tutti": only who created it, never the team.
    pub fn delete_for_everyone(&mut self, chat: &str) -> ClientResult<()> {
        let Some(summary) = self.store.chat(self.me(), chat)? else {
            return Ok(());
        };
        if !self.may_delete_for_everyone(&summary) {
            return Err(ClientError::Other(
                "solo chi ha creato il gruppo può eliminarlo per tutti".into(),
            ));
        }
        self.api.delete_chat(chat)?;
        self.drop_chat(chat, true)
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
        // Who left is out already, even before somebody commits it.
        let mut present = Vec::with_capacity(users.len());
        for user in users {
            if !self.store.has_left(chat, &user)? {
                present.push(user);
            }
        }
        Ok(self.store.set_members(chat, &present)?)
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
            // Deleted for me earlier: writing again brings it back.
            self.store.set_hidden(&chat, false)?;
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
        self.store.set_owner(&chat, self.me())?;
        self.sync_members(&chat)?;
        if members.is_empty() {
            // Only me: my other devices all the same.
            self.bring_in(&chat, &[])?;
        } else {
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
        for user in &users {
            // Back in after leaving.
            self.store.forget_left(chat, user)?;
        }
        let before = self.store.members(chat)?;
        let Some(seq) = self.bring_in(chat, &users)? else {
            return Ok(());
        };
        let present = self.store.members(chat)?;
        let wanted: Vec<&UserId> = users.iter().filter(|u| !before.contains(u)).collect();
        let names: Vec<String> = wanted
            .iter()
            .filter(|u| present.contains(u))
            .map(|u| self.store.user_name(u))
            .collect();
        if names.is_empty() {
            // Only devices of mine came in. If colleagues were asked for,
            // none of them was ready.
            return if wanted.is_empty() {
                Ok(())
            } else {
                Err(ClientError::NotReady)
            };
        }
        let team = self.store.chat_kind(chat)? == Some(ChatKind::Team);
        let text = if team {
            joined_team(&names)
        } else {
            format!("Hai aggiunto {}", names.join(", "))
        };
        self.store.system_message(chat, seq, now_ms(), &text)?;
        Ok(())
    }

    /// One commit that lets into a chat the colleagues in `users` who are
    /// not there (all their devices) and any device of mine that is
    /// missing. Gives the commit's place in the log, or `None` if there was
    /// nobody to let in.
    fn bring_in(&mut self, chat: &str, users: &[UserId]) -> ClientResult<Option<u64>> {
        let me = self.account.user_id.clone();
        let seq = self.commit(chat, |client| {
            // After a retry somebody else may have added them already.
            let leaves = client.mls.members(chat)?;
            let missing: Vec<UserId> = users
                .iter()
                .filter(|u| !leaves.iter().any(|i| &i.user_id == *u))
                .cloned()
                .collect();
            let mine = client.my_devices_missing(&leaves)?;
            if missing.is_empty() && mine.is_empty() {
                return Ok(None);
            }
            let asked_for_people = !missing.is_empty();
            let claimed = client.api.claim_key_packages(missing, mine)?;
            if claimed.packages.is_empty() {
                // Registered or linked, but not started yet: their first
                // start announces them again.
                return if asked_for_people {
                    Err(ClientError::NotReady)
                } else {
                    Ok(None)
                };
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
            let mut added: Vec<UserId> = claimed
                .packages
                .iter()
                .map(|p| p.user_id.clone())
                .filter(|u| u != &me)
                .collect();
            added.sort();
            added.dedup();
            Ok(Some((commit, welcome_to, added, vec![])))
        })?;
        if seq.is_some() {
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
        Ok(seq)
    }

    // ---- my other devices ----------------------------------------------------

    /// The devices of my account, as the server last told: `None` until it
    /// has (nothing is decided on a list this device never saw).
    fn my_devices(&self) -> ClientResult<Option<Vec<DeviceId>>> {
        Ok(self
            .store
            .user(self.me())?
            .map(|u| u.devices)
            .filter(|d| !d.is_empty()))
    }

    /// My devices that are not among these members of a chat.
    fn my_devices_missing(&self, leaves: &[Identity]) -> ClientResult<Vec<DeviceId>> {
        let me = self.me();
        Ok(self
            .my_devices()?
            .unwrap_or_default()
            .into_iter()
            .filter(|d| {
                d != &self.account.device_id
                    && !leaves.iter().any(|i| i.user_id == me && &i.device_id == d)
            })
            .collect())
    }

    /// Brings every conversation in line with the devices of my account:
    /// lets in the ones linked since, takes out the ones signed out. Each
    /// of my devices does this for the others, so nobody else has to trust
    /// the server about whose a new device is. Runs by itself after a sync
    /// that brought news of my devices. Returns whether anything changed.
    pub fn sync_devices(&mut self) -> ClientResult<bool> {
        let Some(known) = self.my_devices()? else {
            return Ok(false);
        };
        let me = self.account.user_id.clone();
        let this = self.account.device_id.clone();
        let signed_out =
            |i: &Identity| i.user_id == me && i.device_id != this && !known.contains(&i.device_id);
        let mut changed = false;
        for chat in self.store.chats(&me)? {
            if !chat.active || !self.mls.has_group(&chat.id)? {
                continue;
            }
            // Most of the time there is nothing to do: look before
            // building anything.
            let leaves = self.mls.members(&chat.id)?;
            if !self.my_devices_missing(&leaves)?.is_empty() {
                changed |= self.bring_in(&chat.id, &[])?.is_some();
            }
            if leaves.iter().any(signed_out) {
                let out = self.commit(&chat.id, |client| {
                    let gone: Vec<Identity> = client
                        .mls
                        .members(&chat.id)?
                        .into_iter()
                        .filter(signed_out)
                        .collect();
                    Ok(client
                        .mls
                        .remove_members(&chat.id, &gone)?
                        .map(|c| (c, vec![], vec![], vec![])))
                })?;
                changed |= out.is_some();
            }
        }
        Ok(changed)
    }

    /// Opens a request to link one more device to this account: its code
    /// goes into a QR for the new device to read.
    pub fn offer_link(&self) -> ClientResult<LinkOffer> {
        let created = self.api.create_link()?;
        Ok(LinkOffer {
            link_id: created.link_id,
            expires_at: created.expires_at,
            secret: LinkSecret::generate(),
        })
    }

    pub fn link_progress(&self, offer: &LinkOffer) -> ClientResult<LinkProgress> {
        let state = self.api.link_state(&offer.link_id)?;
        Ok(match (state.status, state.claim) {
            (LinkStatus::Open, _) | (_, None) => LinkProgress::Waiting,
            (LinkStatus::Refused, _) => LinkProgress::Refused,
            (status, Some(claim)) => {
                let genuine = offer.secret.verify(
                    &offer.link_id,
                    &claim.claim_hash,
                    &claim.device_name,
                    &claim.proof,
                );
                match (genuine, status) {
                    (false, _) => LinkProgress::Forged,
                    (true, LinkStatus::Confirmed) => LinkProgress::Confirmed,
                    (true, _) => LinkProgress::Asked {
                        code: offer.secret.code(&offer.link_id, &claim.claim_hash),
                        device_name: claim.device_name,
                    },
                }
            }
        })
    }

    /// The person's answer to the device that asks. A yes is given only to
    /// a device that read the code, whatever the caller says. Gives the id
    /// the new device will have.
    pub fn answer_link(&self, offer: &LinkOffer, accept: bool) -> ClientResult<Option<DeviceId>> {
        let genuine = matches!(self.link_progress(offer)?, LinkProgress::Asked { .. });
        if accept && !genuine {
            return Err(ClientError::Other(
                "nessun dispositivo che ha letto il codice è in attesa".into(),
            ));
        }
        Ok(self.api.confirm_link(&offer.link_id, accept)?.device_id)
    }

    /// Hands the history of this device to `device`, which `offer` has just
    /// let in: brings it into every conversation, then leaves on the server
    /// a copy of this archive sealed with a key from the QR code. Gives
    /// `None` while the new device is not ready (ask again in a moment),
    /// then how much was handed over.
    pub fn hand_history(
        &mut self,
        offer: &LinkOffer,
        device: &str,
    ) -> ClientResult<Option<HistorySize>> {
        let news = self.pull()?;
        self.deferred.extend(news);
        if !self
            .my_devices()?
            .is_some_and(|mine| mine.iter().any(|d| d == device))
        {
            return Ok(None);
        }
        self.devices_changed = false;
        if self.sync_devices()? {
            self.deferred.push(Update::Chats);
        }
        let me = self.account.user_id.clone();
        for chat in self.store.chats(&me)? {
            let inside = !chat.active
                || !self.mls.has_group(&chat.id)?
                || self
                    .mls
                    .members(&chat.id)?
                    .iter()
                    .any(|i| i.user_id == me && i.device_id == device);
            if !inside {
                // Its key packages are not there yet.
                return Ok(None);
            }
        }
        // What was said while the commits went out belongs in the copy:
        // the new device could not read it by itself.
        let news = self.pull()?;
        self.deferred.extend(news);
        let key = offer.secret.history_key();
        for latest in HISTORY_SIZES {
            let history = self.store.export_history(latest)?;
            let sealed = seal(&key, &history.to_bytes());
            if sealed.len() <= MAX_BLOB_SIZE {
                self.api.leave_history(device, &sealed)?;
                return Ok(Some(history.size()));
            }
        }
        Err(ClientError::Other(
            "la cronologia è troppo grande per passarla al telefono".into(),
        ))
    }

    /// Whether this device, just linked, still waits for the history: until
    /// [`Client::take_history`] brought it or [`Client::skip_history`] gave
    /// it up, do not [`Client::sync`].
    pub fn awaits_history(&self) -> ClientResult<bool> {
        Ok(self.store.note(HISTORY_KEY_NOTE)?.is_some())
    }

    /// Takes the history the computer left, if it is there: `None` means
    /// not yet. An error means it is there but cannot be used.
    pub fn take_history(&mut self) -> ClientResult<Option<HistorySize>> {
        let Some(key) = self.store.note(HISTORY_KEY_NOTE)? else {
            return Ok(Some(HistorySize::default()));
        };
        let Some(sealed) = self.api.waiting_history()? else {
            return Ok(None);
        };
        let unusable = || ClientError::Other("la cronologia ricevuta non si può leggere".into());
        let key: [u8; 32] = key.as_slice().try_into().map_err(|_| unusable())?;
        let plain = decrypt_file(&key, &sealed).map_err(|_| unusable())?;
        let history = History::from_bytes(&plain).ok_or_else(unusable)?;
        self.store.import_history(&history)?;
        self.store.register_all_files()?;
        self.history_through = history.through;
        self.end_history()?;
        Ok(Some(history.size()))
    }

    /// Goes on without the history: this device will show the
    /// conversations from now on.
    pub fn skip_history(&mut self) -> ClientResult<()> {
        self.end_history()
    }

    fn end_history(&mut self) -> ClientResult<()> {
        self.store.clear_note(HISTORY_KEY_NOTE)?;
        // The copy is of no use to anybody else, and it expires by itself.
        if let Err(e) = self.api.forget_history() {
            tracing::debug!("cronologia non tolta dal server: {e}");
        }
        Ok(())
    }

    /// The devices of my account.
    pub fn devices(&self) -> ClientResult<Vec<DeviceInfo>> {
        Ok(self.api.devices()?)
    }

    /// Signs a device of mine out for good and takes it out of every
    /// conversation, so it cannot read what is said from now on.
    pub fn remove_device(&mut self, device: &str) -> ClientResult<()> {
        self.api.remove_device(device)?;
        if device == self.account.device_id {
            // This very device: the server no longer answers it, and the
            // devices that stay take it out of the conversations.
            return Ok(());
        }
        self.refresh_users()?;
        self.sync_devices()?;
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
                    notify: None,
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
                    let caught_up = self.pull()?;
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
        if matches!(body, Body::Trillo) {
            let wait = self.trillo_wait_ms(chat)?;
            if wait > 0 {
                return Err(ClientError::TrilloTooSoon(
                    (wait as u64).div_ceil(1000) as u32
                ));
            }
        }
        let mut body = body;
        if let Body::File { file, .. } | Body::Voice { file, .. } = &mut body
            && !self.fresh.remove(&file.blob)
        {
            // A forward: the file goes to this chat's members too.
            self.share_file(chat, file)?;
        }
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
                notify: content.notify(),
            },
        )?;
        let me = self.me().to_string();
        let at = now_ms();
        self.store.apply(chat, &content, sent.seq, &me, at, true)?;
        self.store.register_files(chat, &content, &me, at)?;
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
                link: None,
            },
        )
    }

    /// Encrypts and uploads a file that stays on the server for good (a
    /// sticker, a group photo), and returns the reference to put in a
    /// message.
    pub fn upload(&self, name: &str, mime: &str, bytes: &[u8]) -> ClientResult<FileRef> {
        let (file, sealed) = seal_file(name, mime, bytes)?;
        let uploaded = self.api.upload_blob(&sealed)?;
        let file = FileRef {
            blob: uploaded.blob_id,
            ..file
        };
        self.keep_copy(&file.blob, &sealed);
        Ok(file)
    }

    /// Encrypts and uploads a file to send in `chat` (a file, a voice
    /// message, the picture of a link): the server keeps it until the
    /// members' computers have it, 30 days at most.
    pub fn upload_to(
        &mut self,
        chat: &str,
        name: &str,
        mime: &str,
        bytes: &[u8],
    ) -> ClientResult<FileRef> {
        let (file, sealed) = seal_file(name, mime, bytes)?;
        let uploaded = self.api.upload_blob_to(&sealed, chat, None)?;
        let file = FileRef {
            blob: uploaded.blob_id,
            ..file
        };
        self.keep_copy(&file.blob, &sealed);
        self.fresh.insert(file.blob.clone());
        Ok(file)
    }

    /// Downloads and decrypts a shared file: the copy kept here first,
    /// then the server. A file gone from the server is asked of the
    /// colleagues (the error says so).
    pub fn download(&mut self, file: &FileRef) -> ClientResult<Vec<u8>> {
        let sealed = match self.sealed(&file.blob) {
            Ok(sealed) => sealed,
            Err(ClientError::Api(e)) if e.status() == Some(404) => {
                self.ask_for_file(&file.blob)?;
                return Err(ClientError::Other(FILE_GONE.into()));
            }
            Err(e) => return Err(e),
        };
        open_file(file, &sealed)
    }

    /// The encrypted bytes of a file, from here or from the server.
    fn sealed(&self, blob: &str) -> ClientResult<Vec<u8>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(bytes) = self.keep.as_ref().and_then(|k| k.get(blob)) {
            return Ok(bytes);
        }
        let target = self.store.moved(blob)?.unwrap_or_else(|| blob.to_string());
        let sealed = self.api.download_blob(&target)?;
        self.keep_copy(blob, &sealed);
        Ok(sealed)
    }

    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
    fn keep_copy(&self, blob: &str, sealed: &[u8]) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(keep) = &self.keep {
            keep.put(blob, sealed);
        }
    }

    /// A file sent again (a forward) goes to this chat's members too; if
    /// it is gone from the server, the copy kept here goes up again.
    fn share_file(&mut self, chat: &str, file: &mut FileRef) -> ClientResult<()> {
        match self.api.share_blob(&file.blob, chat) {
            Ok(()) => Ok(()),
            Err(e) if e.status() == Some(404) => {
                let sealed = self.sealed(&file.blob).map_err(|_| {
                    ClientError::Other(
                        "il file non è più sul server e qui non ce n'è una copia".into(),
                    )
                })?;
                let uploaded = self.api.upload_blob_to(&sealed, chat, None)?;
                self.keep_copy(&uploaded.blob_id, &sealed);
                file.blob = uploaded.blob_id;
                Ok(())
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Asks the chat of a file for it again, if not asked too recently:
    /// first the devices of who sent it, later anybody who has it.
    /// Returns whether a request went out.
    pub fn ask_for_file(&mut self, blob: &str) -> ClientResult<bool> {
        let Some(known) = self.store.known_file(blob)? else {
            return Ok(false);
        };
        let now = now_ms();
        let asked = self.store.asked(blob)?;
        if !ask_due(asked, now) {
            return Ok(false);
        }
        let anyone = asked.is_some();
        self.store.note_asked(blob, now)?;
        self.send(
            &known.chat,
            Body::FileWanted {
                blob: blob.to_string(),
                anyone,
            },
        )?;
        Ok(true)
    }

    /// Uploads again, for the device that asked, the files colleagues
    /// asked for that this computer has.
    fn answer_asks(&mut self) {
        for ask in std::mem::take(&mut self.asks) {
            if let Err(e) = self.answer_ask(&ask) {
                tracing::warn!("file richiesto non rimandato: {e}");
            }
        }
    }

    fn answer_ask(&mut self, ask: &FileAsk) -> ClientResult<()> {
        if ask.device == self.account.device_id {
            return Ok(());
        }
        let Some(known) = self.store.known_file(&ask.blob)? else {
            return Ok(());
        };
        if known.chat != ask.chat || !(ask.anyone || known.sender == self.account.user_id) {
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        let sealed = self.keep.as_ref().and_then(|k| k.get(&ask.blob));
        #[cfg(target_arch = "wasm32")]
        let sealed: Option<Vec<u8>> = None;
        let Some(sealed) = sealed else {
            return Ok(());
        };
        let uploaded = self
            .api
            .upload_blob_to(&sealed, &ask.chat, Some(&ask.device))?;
        self.send(
            &ask.chat,
            Body::FileAgain {
                blob: ask.blob.clone(),
                again: uploaded.blob_id,
            },
        )?;
        Ok(())
    }

    /// From now on this computer keeps a copy of every file it sends or
    /// receives, in `keep`, and tells the server so (once).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn keep_files(&mut self, keep: crate::files::Keep) -> ClientResult<()> {
        const KEEPER_NOTE: &str = "files_keeper";
        self.store.register_all_files()?;
        if self.store.note(KEEPER_NOTE)?.is_none() {
            self.api.keep_files()?;
            self.store.set_note(KEEPER_NOTE, b"1")?;
        }
        self.keep = Some(keep);
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn kept(&self) -> Option<&crate::files::Keep> {
        self.keep.as_ref()
    }

    /// Files of the messages here that this computer does not keep yet,
    /// with where to download each (its id, or where it was uploaded
    /// again), the oldest first. Files asked for and not back yet wait.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn missing_files(&self, limit: usize) -> ClientResult<Vec<(String, String)>> {
        let Some(keep) = &self.keep else {
            return Ok(vec![]);
        };
        let mut todo = vec![];
        for known in self.store.known_files()? {
            let blob = known.file.blob;
            if keep.has(&blob) {
                continue;
            }
            let moved = self.store.moved(&blob)?;
            // Asked for and not back yet: tried again when it is time to
            // ask again (anybody, this time).
            let asked = self.store.asked(&blob)?;
            if moved.is_none() && asked.is_some() && !ask_due(asked, now_ms()) {
                continue;
            }
            let target = moved.unwrap_or_else(|| blob.clone());
            todo.push((blob, target));
            if todo.len() >= limit {
                break;
            }
        }
        Ok(todo)
    }

    /// This archive as the backup of the chats holds it (a history).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn chat_archive(&self) -> ClientResult<Vec<u8>> {
        Ok(self.store.export_history(None)?.to_bytes())
    }

    /// Adds to this archive what a backup of the chats has and it lacks.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn restore_chats(&mut self, archive: &[u8]) -> ClientResult<HistorySize> {
        let history = History::from_bytes(archive).ok_or_else(|| {
            ClientError::Other("il backup è di una versione di Trillo più recente".into())
        })?;
        self.store.restore_history(&history)?;
        self.store.register_all_files()?;
        Ok(history.size())
    }

    /// The month (`YYYY-MM`) of the last backup of the chats here, if any.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn chat_backup_month(&self) -> ClientResult<Option<String>> {
        Ok(self
            .store
            .note(CHAT_BACKUP_NOTE)?
            .map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_chat_backup_month(&self, month: Option<&str>) -> ClientResult<()> {
        match month {
            Some(m) => self.store.set_note(CHAT_BACKUP_NOTE, m.as_bytes())?,
            None => self.store.clear_note(CHAT_BACKUP_NOTE)?,
        }
        Ok(())
    }

    /// Each kept file with the time of its message, for the backup.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn backup_list(&self) -> ClientResult<Vec<(String, i64)>> {
        Ok(self
            .store
            .known_files()?
            .into_iter()
            .map(|k| (k.file.blob, k.at))
            .collect())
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

    /// Changes my name, as the whole team sees it.
    pub fn set_name(&self, name: &str) -> ClientResult<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ClientError::Other("il nome non può essere vuoto".into()));
        }
        let me = self.api.update_me(&UpdateMe {
            display_name: Some(name.to_string()),
            ..Default::default()
        })?;
        self.store.save_user(&me)?;
        Ok(())
    }

    /// Sets my profile photo (a small square JPEG or PNG the app already
    /// cut and shrank), or takes it away with `None`. Like my name and
    /// status line, the photo is for the whole team: it is kept on the
    /// team's server as it is, not end-to-end encrypted.
    pub fn set_photo(&self, picture: Option<&[u8]>) -> ClientResult<()> {
        let avatar = match picture {
            Some(bytes) => {
                if bytes.is_empty() || bytes.len() > trillo_protocol::api::MAX_PHOTO_SIZE {
                    return Err(ClientError::Other("la foto è troppo grande".into()));
                }
                Some(self.api.upload_blob(bytes)?.blob_id)
            }
            None => None,
        };
        let me = self.api.update_me(&UpdateMe {
            avatar: Some(avatar),
            ..Default::default()
        })?;
        self.store.save_user(&me)?;
        Ok(())
    }

    /// The bytes of a profile photo (the `avatar` of a colleague).
    pub fn photo(&self, avatar: &str) -> ClientResult<Vec<u8>> {
        Ok(self.api.download_blob(avatar)?)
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

    /// Tells the server what this device received in calls since its last
    /// report: it keeps the month's total, to warn before the call
    /// server's free allowance runs out.
    pub fn report_call_usage(&self, bytes: u64, seconds: u64) -> ClientResult<()> {
        Ok(self
            .api
            .report_call_usage(&trillo_protocol::api::CallUsageReport { bytes, seconds })?)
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

/// Whether a file asked for `asked` (last time, times) may be asked again:
/// after an hour, then two, three…, five times at most.
fn ask_due(asked: Option<(i64, u32)>, now: i64) -> bool {
    match asked {
        None => true,
        Some((_, times)) if times >= ASK_TIMES => false,
        Some((at, times)) => now - at >= ASK_AGAIN_MS * i64::from(times),
    }
}

/// A file squeezed if that helps, then encrypted: its reference (without
/// the server's id yet) and the bytes to upload.
fn seal_file(name: &str, mime: &str, bytes: &[u8]) -> ClientResult<(FileRef, Vec<u8>)> {
    if bytes.len() > MAX_BLOB_SIZE - 64 {
        return Err(ClientError::Other(format!(
            "il file supera {} MB",
            MAX_BLOB_SIZE / (1024 * 1024)
        )));
    }
    let squeezed = crate::files::squeeze(name, mime, bytes);
    let (key, sealed) = encrypt_file(squeezed.as_deref().unwrap_or(bytes));
    Ok((
        FileRef {
            blob: String::new(),
            key: key.to_vec(),
            name: name.to_string(),
            size: bytes.len() as u64,
            mime: mime.to_string(),
            deflate: squeezed.is_some(),
        },
        sealed,
    ))
}

/// The bytes of a file, from what was downloaded.
pub fn open_file(file: &FileRef, sealed: &[u8]) -> ClientResult<Vec<u8>> {
    let key: [u8; 32] = file
        .key
        .as_slice()
        .try_into()
        .map_err(|_| ClientError::Other("chiave del file non valida".into()))?;
    let plain = decrypt_file(&key, sealed).map_err(|e| ClientError::Other(e.to_string()))?;
    if file.deflate {
        crate::files::unsqueeze(&plain).map_err(ClientError::Other)
    } else {
        Ok(plain)
    }
}

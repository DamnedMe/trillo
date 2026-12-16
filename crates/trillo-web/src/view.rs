//! What the page sees: plain data, in JSON.
//!
//! These types are the web app's own protocol with its engine. They are
//! kept apart from the engine's inner types so that the archive can change
//! without touching the page, and so that nothing secret slips through:
//! an [`AccountView`] has no token.

use serde::Serialize;
use trillo_core::calendar::CalendarEvent;
use trillo_core::client::Update;
use trillo_core::content::{Content, EventInfo, Rsvp};
use trillo_core::store::{Account, ChatSummary, Message, PollTally, User};
use trillo_protocol::Presence;
use trillo_protocol::api::ChatKind;

#[derive(Serialize)]
pub struct AccountView {
    pub server: String,
    pub user_id: String,
    pub device_id: String,
}

impl From<&Account> for AccountView {
    fn from(a: &Account) -> Self {
        Self {
            server: a.server.clone(),
            user_id: a.user_id.clone(),
            device_id: a.device_id.clone(),
        }
    }
}

#[derive(Serialize)]
pub struct UserView {
    pub id: String,
    pub name: String,
    pub presence: Presence,
    pub status: String,
    pub avatar: Option<String>,
}

impl From<User> for UserView {
    fn from(u: User) -> Self {
        Self {
            id: u.id,
            name: u.name,
            presence: u.presence,
            status: u.status,
            avatar: u.avatar,
        }
    }
}

#[derive(Serialize)]
pub struct ChatView {
    pub id: String,
    pub kind: ChatKind,
    pub title: String,
    pub members: Vec<String>,
    pub last_at: i64,
    pub last_preview: String,
    pub unread: u32,
    pub trillo: bool,
    /// When I last sent a trillo here (ms since 1970): the next one waits a minute.
    pub my_trillo_at: Option<i64>,
    pub pinned: bool,
    pub muted: bool,
    pub active: bool,
    pub archived: bool,
    /// Who created it, when known: only they may delete a group for all.
    pub owner: Option<String>,
    /// Deleted for everyone by who created it.
    pub gone: bool,
}

impl From<ChatSummary> for ChatView {
    fn from(c: ChatSummary) -> Self {
        Self {
            id: c.id,
            kind: c.kind,
            title: c.title,
            members: c.members,
            last_at: c.last_at,
            last_preview: c.last_preview,
            unread: c.unread,
            trillo: c.trillo,
            my_trillo_at: c.my_trillo_at,
            pinned: c.pinned,
            muted: c.muted,
            active: c.active,
            archived: c.archived,
            owner: c.owner,
            gone: c.gone,
        }
    }
}

#[derive(Serialize)]
pub struct MessageView {
    pub chat_id: String,
    pub seq: u64,
    pub sender: String,
    pub at: i64,
    pub edited: bool,
    pub deleted: bool,
    /// The message itself: `id`, `type` and the fields of that type.
    pub content: Content,
    /// One line that stands for it, for the kinds the page cannot show yet.
    pub preview: String,
    pub reactions: Vec<ReactionView>,
    pub tally: Option<TallyView>,
    pub event: Option<EventView>,
    /// For a message of mine in a list: how many of the others have read
    /// it. Zero in an update, where nobody can have yet.
    pub read_by: u32,
}

#[derive(Serialize)]
pub struct ReactionView {
    pub emoji: String,
    pub users: Vec<String>,
}

#[derive(Serialize)]
pub struct TallyView {
    pub counts: Vec<u32>,
    pub voters: u32,
    pub mine: Vec<u16>,
    pub who: Vec<String>,
}

impl From<PollTally> for TallyView {
    fn from(t: PollTally) -> Self {
        Self {
            counts: t.counts,
            voters: t.voters,
            mine: t.mine,
            who: t.who,
        }
    }
}

#[derive(Serialize)]
pub struct EventView {
    pub chat_id: String,
    pub id: String,
    pub creator: String,
    pub info: EventInfo,
    pub cancelled: bool,
    pub invited: Vec<String>,
    pub answers: Vec<AnswerView>,
}

#[derive(Serialize)]
pub struct AnswerView {
    pub user: String,
    pub answer: Rsvp,
}

impl From<CalendarEvent> for EventView {
    fn from(e: CalendarEvent) -> Self {
        Self {
            chat_id: e.chat_id,
            id: e.id,
            creator: e.creator,
            info: e.info,
            cancelled: e.cancelled,
            invited: e.invited,
            answers: e
                .answers
                .into_iter()
                .map(|(user, answer)| AnswerView { user, answer })
                .collect(),
        }
    }
}

impl From<Message> for MessageView {
    fn from(m: Message) -> Self {
        Self {
            chat_id: m.chat_id,
            seq: m.seq,
            sender: m.sender,
            at: m.at,
            edited: m.edited,
            deleted: m.deleted,
            preview: m.content.preview(),
            content: m.content,
            reactions: m
                .reactions
                .into_iter()
                .map(|(emoji, users)| ReactionView { emoji, users })
                .collect(),
            tally: m.tally.map(Into::into),
            event: m.event.map(Into::into),
            read_by: 0,
        }
    }
}

/// Something the page should show, as [`Update`] says it.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UpdateView {
    Users,
    Chats,
    Message { message: Box<MessageView> },
    Changed { chat_id: String },
    Trillo { chat_id: String, from: String },
    Calendar,
    Calls,
}

impl From<Update> for UpdateView {
    fn from(u: Update) -> Self {
        match u {
            Update::Users => Self::Users,
            Update::Chats => Self::Chats,
            Update::Message(message) => Self::Message {
                message: Box::new((*message).into()),
            },
            Update::Changed(chat_id) => Self::Changed { chat_id },
            Update::Trillo { chat_id, from } => Self::Trillo { chat_id, from },
            Update::Calendar => Self::Calendar,
            Update::Calls => Self::Calls,
        }
    }
}

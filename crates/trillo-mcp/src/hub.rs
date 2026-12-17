//! What agents and the window share: the user's policy, the writes that
//! wait for the user's OK, the time windows in which an agent writes alone,
//! and the events agents wait for.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use trillo_core::client::Client;
use trillo_core::content::{Body, EventInfo, Rsvp};
use trillo_core::time::now_ms;

use crate::policy::Policy;
use crate::view::{self, Names};
use crate::{Host, Job};

/// Events kept for agents that come back for them.
const KEPT_EVENTS: usize = 500;
/// After an agent last waited for events, how long the engine keeps
/// looking for new ones.
const WATCH_FOR: Duration = Duration::from_secs(15 * 60);
/// Messages looked at per chat when looking for news.
const SCAN_DEPTH: u32 = 25;
/// Proposals that may wait at the same time (one message per chat, plus
/// reactions and the rest).
pub const MAX_PENDING: usize = 30;

/// A picture an agent wants to send.
#[derive(Debug, Clone)]
pub struct Picture {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Something an agent wants to do in a chat.
#[derive(Debug, Clone)]
pub enum Draft {
    Message {
        text: String,
        reply_to: Option<String>,
        /// What the message answers, in short (for the card).
        about: String,
        pictures: Vec<Picture>,
    },
    Reaction {
        target: String,
        emoji: String,
        about: String,
    },
    Poll {
        question: String,
        options: Vec<String>,
        multiple: bool,
    },
    Vote {
        poll: String,
        choices: Vec<u16>,
        about: String,
    },
    Event(EventInfo),
    Rsvp {
        event: String,
        answer: Rsvp,
        about: String,
    },
    Trillo,
}

impl Draft {
    fn kind(&self) -> CardKind {
        match self {
            Draft::Message { .. } => CardKind::Message,
            Draft::Reaction { .. } => CardKind::Reaction,
            Draft::Poll { .. } => CardKind::Poll,
            Draft::Vote { .. } => CardKind::Vote,
            Draft::Event(_) => CardKind::Event,
            Draft::Rsvp { .. } => CardKind::Rsvp,
            Draft::Trillo => CardKind::Trillo,
        }
    }

    /// The name agents know it by.
    fn name(&self) -> &'static str {
        match self {
            Draft::Message { .. } => "message",
            Draft::Reaction { .. } => "reaction",
            Draft::Poll { .. } => "poll",
            Draft::Vote { .. } => "vote",
            Draft::Event(_) => "event",
            Draft::Rsvp { .. } => "rsvp",
            Draft::Trillo => "trillo",
        }
    }

    /// Sends it. Answers the id of the new message, when there is one.
    pub fn execute(&self, client: &mut Client, chat: &str) -> Result<Option<String>, String> {
        let sent = |r: Result<trillo_core::content::Content, trillo_core::client::ClientError>| {
            r.map(|c| Some(c.id)).map_err(|e| e.to_string())
        };
        match self {
            Draft::Message {
                text,
                reply_to,
                pictures,
                ..
            } => {
                let mut first = None;
                if !text.trim().is_empty() {
                    first = sent(client.send(
                        chat,
                        Body::Text {
                            text: text.clone(),
                            reply_to: reply_to.clone(),
                            forwarded_from: None,
                            link: None,
                        },
                    ))?;
                }
                for p in pictures {
                    let file = client
                        .upload_to(chat, &p.name, &p.mime, &p.bytes)
                        .map_err(|e| format!("immagine non inviata: {e}"))?;
                    let id = sent(client.send(
                        chat,
                        Body::File {
                            file,
                            caption: String::new(),
                            forwarded_from: None,
                        },
                    ))?;
                    first = first.or(id);
                }
                Ok(first)
            }
            Draft::Reaction { target, emoji, .. } => {
                // Sending the same reaction again would take it away.
                let me = client.me().to_string();
                let already = client
                    .message(chat, target)
                    .map_err(|e| e.to_string())?
                    .is_some_and(|m| {
                        m.reactions
                            .iter()
                            .any(|(e, who)| e == emoji && who.contains(&me))
                    });
                if already {
                    return Ok(None);
                }
                sent(client.send(
                    chat,
                    Body::Reaction {
                        target: target.clone(),
                        emoji: emoji.clone(),
                    },
                ))
                .map(|_| None)
            }
            Draft::Poll {
                question,
                options,
                multiple,
            } => sent(client.send(
                chat,
                Body::Poll {
                    question: question.clone(),
                    options: options.clone(),
                    multiple: *multiple,
                },
            )),
            Draft::Vote { poll, choices, .. } => sent(client.send(
                chat,
                Body::Vote {
                    poll: poll.clone(),
                    choices: choices.clone(),
                },
            ))
            .map(|_| None),
            Draft::Event(info) => sent(client.plan_event(chat, info.clone())),
            Draft::Rsvp { event, answer, .. } => client
                .answer_event(chat, event, *answer)
                .map(|()| None)
                .map_err(|e| e.to_string()),
            Draft::Trillo => sent(client.send(chat, Body::Trillo)),
        }
    }
}

/// An agent asks to write in a chat without review for a while.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeAsk {
    pub minutes: u32,
    pub reason: String,
}

#[derive(Debug, Clone)]
struct Proposal {
    id: String,
    chat: String,
    agent: String,
    draft: Draft,
    ask: Option<FreeAsk>,
    at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    Message,
    Reaction,
    Poll,
    Vote,
    Event,
    Rsvp,
    Trillo,
}

/// A proposal as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub chat: String,
    /// Who proposes it ("Claude Code", "Cursor"…).
    pub agent: String,
    pub kind: CardKind,
    /// The text of the message, or what is proposed, in a line.
    pub text: String,
    /// What it answers or concerns (the message reacted to, the poll…).
    pub about: String,
    pub pictures: usize,
    /// The agent asks to write alone for this long (0: it does not ask).
    pub ask_minutes: u32,
    pub ask_reason: String,
    pub at: i64,
}

struct Watch {
    /// Until when the engine looks for news (an agent waited recently).
    until: Option<Instant>,
    /// The newest message seen per chat.
    seen: HashMap<String, u64>,
    /// The reactions on my recent messages, per message.
    reactions: HashMap<String, Vec<(String, Vec<String>)>>,
}

struct State {
    policy: Policy,
    proposals: Vec<Proposal>,
    next_id: u64,
    /// Chat → until when agents write there without review.
    free: HashMap<String, i64>,
    events: VecDeque<(u64, Value)>,
    next_event: u64,
    watch: Watch,
    /// Messages agents sent, to tell them apart in `user_sent`.
    by_agent: VecDeque<String>,
}

pub struct Hub {
    host: Arc<dyn Host>,
    state: Mutex<State>,
    news: tokio::sync::Notify,
}

impl Hub {
    pub fn new(host: Arc<dyn Host>, policy: Policy) -> Arc<Self> {
        Arc::new(Self {
            host,
            state: Mutex::new(State {
                policy,
                proposals: vec![],
                next_id: 1,
                free: HashMap::new(),
                events: VecDeque::new(),
                next_event: 1,
                watch: Watch {
                    until: None,
                    seen: HashMap::new(),
                    reactions: HashMap::new(),
                },
                by_agent: VecDeque::new(),
            }),
            news: tokio::sync::Notify::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn host(&self) -> &Arc<dyn Host> {
        &self.host
    }

    pub fn policy(&self) -> Policy {
        self.lock().policy.clone()
    }

    /// The user changed the settings: proposals for chats agents may no
    /// longer write in are dropped.
    pub fn set_policy(&self, policy: Policy) {
        let mut stale = vec![];
        let closed;
        {
            let mut s = self.lock();
            s.policy = policy;
            let (keep, gone): (Vec<_>, Vec<_>) =
                std::mem::take(&mut s.proposals).into_iter().partition(|p| {
                    s.policy.can_write(&p.chat) || is_plan(&p.draft, &s.policy, &p.chat)
                });
            s.proposals = keep;
            let policy = s.policy.clone();
            let ended: Vec<String> = s
                .free
                .keys()
                .filter(|chat| !policy.can_write(chat))
                .cloned()
                .collect();
            for chat in &ended {
                s.free.remove(chat);
            }
            closed = ended;
            stale.extend(gone);
        }
        for p in &stale {
            self.resolved(p, "stale", None, None);
        }
        for chat in &closed {
            self.push(json!({"type": "free_writing_changed", "chat_id": chat, "until": null}));
        }
        if !stale.is_empty() || !closed.is_empty() {
            self.host.changed();
        }
    }

    /// Runs `f` with the client on the engine thread and waits for it.
    pub async fn with<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Client) -> T + Send + 'static,
    ) -> Result<T, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move |client| {
            let _ = tx.send(f(client));
        });
        if !self.host.run(job, false) {
            return Err("Trillo is closing".into());
        }
        rx.await.map_err(|_| "Trillo is closing".to_string())
    }

    // ---- writing --------------------------------------------------------

    /// Until when agents may write in `chat` without review, if they may.
    pub fn free_until(&self, chat: &str) -> Option<i64> {
        let s = self.lock();
        s.free.get(chat).copied().filter(|until| *until > now_ms())
    }

    /// Whether a write in `chat` goes out at once.
    pub fn direct(&self, chat: &str) -> bool {
        !self.lock().policy.review || self.free_until(chat).is_some()
    }

    /// Sends at once (no review), and tells agents.
    pub async fn send_now(&self, chat: &str, draft: Draft) -> Result<Option<String>, String> {
        let owned = chat.to_string();
        let d = draft.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move |client| {
            let _ = tx.send(d.execute(client, &owned));
        });
        if !self.host.run(job, true) {
            return Err("Trillo is closing".into());
        }
        let id = rx.await.map_err(|_| "Trillo is closing".to_string())??;
        if let Some(id) = &id {
            self.note_agent_message(id);
        }
        Ok(id)
    }

    fn note_agent_message(&self, id: &str) {
        let mut s = self.lock();
        s.by_agent.push_back(id.to_string());
        while s.by_agent.len() > 200 {
            s.by_agent.pop_front();
        }
    }

    /// Puts a proposal in front of the user. A new message in a chat takes
    /// the place of the one still waiting there.
    pub fn propose(
        &self,
        chat: &str,
        agent: &str,
        draft: Draft,
        ask: Option<FreeAsk>,
    ) -> Result<String, String> {
        let replaced;
        let id;
        {
            let mut s = self.lock();
            let is_message = matches!(draft, Draft::Message { .. });
            replaced = if is_message {
                s.proposals
                    .iter()
                    .position(|p| p.chat == chat && matches!(p.draft, Draft::Message { .. }))
                    .map(|i| s.proposals.remove(i))
            } else {
                None
            };
            if s.proposals.len() >= MAX_PENDING {
                return Err(format!(
                    "{MAX_PENDING} proposals are already waiting for the user: wait for proposal_resolved events"
                ));
            }
            id = format!("p{}", s.next_id);
            s.next_id += 1;
            s.proposals.push(Proposal {
                id: id.clone(),
                chat: chat.to_string(),
                agent: agent.to_string(),
                draft,
                ask,
                at: now_ms(),
            });
        }
        if let Some(old) = replaced {
            self.resolved(&old, "superseded", None, None);
        }
        self.host.changed();
        Ok(id)
    }

    /// The proposals waiting, oldest first.
    pub fn cards(&self) -> Vec<Card> {
        self.lock()
            .proposals
            .iter()
            .map(|p| {
                let (text, about, pictures) = match &p.draft {
                    Draft::Message {
                        text,
                        about,
                        pictures,
                        ..
                    } => (text.clone(), about.clone(), pictures.len()),
                    Draft::Reaction { emoji, about, .. } => (emoji.clone(), about.clone(), 0),
                    Draft::Poll {
                        question, options, ..
                    } => (question.clone(), options.join(" · "), 0),
                    Draft::Vote { about, .. } => (about.clone(), String::new(), 0),
                    Draft::Event(info) => (
                        info.title.clone(),
                        format!(
                            "{} – {}",
                            view::time(info.start_ms).replace('T', " "),
                            view::time(info.end_ms).replace('T', " ")
                        ),
                        0,
                    ),
                    Draft::Rsvp { answer, about, .. } => (
                        match answer {
                            Rsvp::Yes => "Ci sarò".into(),
                            Rsvp::Maybe => "Forse".into(),
                            Rsvp::No => "Non ci sarò".into(),
                        },
                        about.clone(),
                        0,
                    ),
                    Draft::Trillo => ("Trillo!".into(), String::new(), 0),
                };
                Card {
                    id: p.id.clone(),
                    chat: p.chat.clone(),
                    agent: p.agent.clone(),
                    kind: p.draft.kind(),
                    text,
                    about,
                    pictures,
                    ask_minutes: p.ask.as_ref().map(|a| a.minutes).unwrap_or(0),
                    ask_reason: p.ask.as_ref().map(|a| a.reason.clone()).unwrap_or_default(),
                    at: p.at,
                }
            })
            .collect()
    }

    fn take(&self, id: &str) -> Option<Proposal> {
        let mut s = self.lock();
        let i = s.proposals.iter().position(|p| p.id == id)?;
        Some(s.proposals.remove(i))
    }

    /// The user said yes. With `grant`, the agent's ask to write alone in
    /// that chat is granted too.
    pub fn approve(self: &Arc<Self>, id: &str, grant: bool) {
        let Some(p) = self.take(id) else { return };
        let until = match (&p.ask, grant) {
            (Some(ask), true) => Some(self.grant(&p.chat, ask.minutes)),
            _ => None,
        };
        self.host.changed();
        let hub = Arc::clone(self);
        let sent = self.host.run(
            Box::new(move |client| match p.draft.execute(client, &p.chat) {
                Ok(message) => {
                    if let Some(m) = &message {
                        hub.note_agent_message(m);
                    }
                    hub.resolved(&p, "sent", message, until);
                }
                Err(e) => hub.resolved_with(&p, "failed", json!({"error": e})),
            }),
            true,
        );
        if !sent {
            tracing::warn!("proposta non inviata: Trillo si sta chiudendo");
        }
    }

    pub fn discard(&self, id: &str) {
        if let Some(p) = self.take(id) {
            self.resolved(&p, "discarded", None, None);
            self.host.changed();
        }
    }

    /// The user takes the message over: its text goes to the composer and
    /// they send it themselves (answered: the text).
    pub fn edit(&self, id: &str) -> Option<String> {
        let p = self.take(id)?;
        self.resolved(&p, "edited", None, None);
        self.host.changed();
        match p.draft {
            Draft::Message { text, .. } => Some(text),
            _ => None,
        }
    }

    /// The user wants another version: `feedback` says what to change.
    pub fn revise(&self, id: &str, feedback: &str) {
        if let Some(p) = self.take(id) {
            self.resolved_with(&p, "revision_requested", json!({"feedback": feedback}));
            self.host.changed();
        }
    }

    /// Lets agents write in `chat` without review for `minutes`.
    pub fn grant(&self, chat: &str, minutes: u32) -> i64 {
        let until = now_ms() + i64::from(minutes) * 60_000;
        self.lock().free.insert(chat.to_string(), until);
        self.push(json!({
            "type": "free_writing_changed",
            "chat_id": chat,
            "until": view::time(until),
        }));
        self.host.changed();
        until
    }

    /// Ends the time window of a chat.
    pub fn stop_free(&self, chat: &str) {
        if self.lock().free.remove(chat).is_some() {
            self.push(json!({"type": "free_writing_changed", "chat_id": chat, "until": null}));
            self.host.changed();
        }
    }

    /// The chats where agents write alone now, and until when.
    pub fn free_chats(&self) -> Vec<(String, i64)> {
        let now = now_ms();
        let mut out: Vec<_> = self
            .lock()
            .free
            .iter()
            .filter(|(_, until)| **until > now)
            .map(|(c, u)| (c.clone(), *u))
            .collect();
        out.sort();
        out
    }

    fn resolved(&self, p: &Proposal, outcome: &str, message: Option<String>, until: Option<i64>) {
        let mut extra = json!({});
        if let Some(m) = message {
            extra["message_id"] = m.into();
        }
        if let Some(u) = until {
            extra["free_until"] = view::time(u).into();
        }
        self.resolved_with(p, outcome, extra);
    }

    fn resolved_with(&self, p: &Proposal, outcome: &str, extra: Value) {
        let mut v = json!({
            "type": "proposal_resolved",
            "proposal_id": p.id,
            "kind": p.draft.name(),
            "chat_id": p.chat,
            "outcome": outcome,
        });
        if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
            o.extend(e);
        }
        self.push(v);
    }

    // ---- events ---------------------------------------------------------

    fn push(&self, event: Value) {
        {
            let mut s = self.lock();
            let n = s.next_event;
            s.next_event += 1;
            s.events.push_back((n, event));
            while s.events.len() > KEPT_EVENTS {
                s.events.pop_front();
            }
        }
        self.news.notify_waiters();
    }

    /// Events from `since` on (all of them from now, without it), waiting
    /// up to `timeout` for the first. Answers them and the cursor for the
    /// next call.
    pub async fn wait(&self, since: Option<u64>, timeout: Duration) -> (Vec<Value>, u64) {
        let deadline = tokio::time::Instant::now() + timeout;
        let since = {
            let mut s = self.lock();
            s.watch.until = Some(Instant::now() + WATCH_FOR);
            since.unwrap_or(s.next_event)
        };
        // Look at once: a message may have arrived just before this call.
        let _ = self.host.run(Box::new(|_| {}), false);
        loop {
            let notified = self.news.notified();
            {
                let s = self.lock();
                let found: Vec<Value> = s
                    .events
                    .iter()
                    .filter(|(n, _)| *n >= since)
                    .map(|(_, v)| v.clone())
                    .collect();
                if !found.is_empty() || tokio::time::Instant::now() >= deadline {
                    return (found, s.next_event);
                }
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                let s = self.lock();
                return (vec![], s.next_event.max(since));
            }
        }
    }

    /// Looks for news in the allowed chats (on the engine thread, after
    /// every change): new messages, mine and others', and new reactions on
    /// my own messages. Only while an agent is waiting for events.
    pub fn scan(&self, client: &Client) {
        let (policy, watching) = {
            let s = self.lock();
            (
                s.policy.clone(),
                s.watch.until.is_some_and(|u| u > Instant::now()),
            )
        };
        if !watching || !policy.enabled {
            let mut s = self.lock();
            s.watch.seen.clear();
            s.watch.reactions.clear();
            return;
        }
        let Ok(chats) = client.chats() else { return };
        let users = client.users().unwrap_or_default();
        let names = Names::new(client.me(), &users);
        let mut found = vec![];
        for chat in chats.iter().filter(|c| policy.can_read(&c.id)) {
            let Ok(messages) = client.messages(&chat.id, None, SCAN_DEPTH) else {
                continue;
            };
            let newest = messages.iter().map(|m| m.seq).max().unwrap_or(0);
            let mut s = self.lock();
            let seen = s.watch.seen.get(&chat.id).copied();
            s.watch
                .seen
                .insert(chat.id.clone(), newest.max(seen.unwrap_or(0)));
            for m in messages.iter().filter(|m| m.sender == names.me) {
                let now = m.reactions.clone();
                let before = s.watch.reactions.insert(m.content.id.clone(), now.clone());
                if seen.is_some() && before.is_some_and(|b| b != now) {
                    let v = view::message(m, &names);
                    found.push(json!({
                        "type": "reaction_changed",
                        "chat_id": chat.id,
                        "chat": chat.title,
                        "message_id": m.content.id,
                        "reactions": v.get("reactions").cloned().unwrap_or(json!([])),
                    }));
                }
            }
            // The first look only learns where each chat stands.
            let Some(seen) = seen else { continue };
            for m in messages.iter().filter(|m| m.seq > seen && view::visible(m)) {
                let mine = m.sender == names.me;
                let mut v = json!({
                    "type": if mine { "user_sent" } else { "new_message" },
                    "chat_id": chat.id,
                    "chat": chat.title,
                    "message": view::message(m, &names),
                });
                if mine && s.by_agent.contains(&m.content.id) {
                    v["by_agent"] = true.into();
                }
                found.push(v);
            }
        }
        for v in found {
            self.push(v);
        }
    }
}

/// An event or an answer to one goes through the calendar permission
/// rather than the write one.
fn is_plan(d: &Draft, policy: &Policy, chat: &str) -> bool {
    matches!(d, Draft::Event(_) | Draft::Rsvp { .. }) && policy.can_plan() && policy.can_read(chat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::Access;

    struct NoEngine(Mutex<u32>);

    impl Host for NoEngine {
        fn run(&self, _job: Job, _writes: bool) -> bool {
            true
        }
        fn file_text(&self, _: &str, _: &[u8]) -> Option<String> {
            None
        }
        fn changed(&self) {
            *self.0.lock().unwrap() += 1;
        }
    }

    fn hub() -> Arc<Hub> {
        Hub::new(
            Arc::new(NoEngine(Mutex::new(0))),
            Policy {
                enabled: true,
                chats: Access::Tutte,
                write: true,
                ..Policy::default()
            },
        )
    }

    fn text(t: &str) -> Draft {
        Draft::Message {
            text: t.into(),
            reply_to: None,
            about: String::new(),
            pictures: vec![],
        }
    }

    #[tokio::test]
    async fn a_new_message_replaces_the_one_waiting_in_the_same_chat() {
        let hub = hub();
        let first = hub.propose("c", "Claude", text("uno"), None).unwrap();
        hub.propose("c", "Claude", text("due"), None).unwrap();
        hub.propose("d", "Claude", text("tre"), None).unwrap();
        hub.propose(
            "c",
            "Claude",
            Draft::Reaction {
                target: "m".into(),
                emoji: "👍".into(),
                about: String::new(),
            },
            None,
        )
        .unwrap();
        let cards = hub.cards();
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[0].text, "due");
        let (events, _) = hub.wait(Some(0), Duration::from_millis(10)).await;
        assert_eq!(events[0]["proposal_id"], first.as_str());
        assert_eq!(events[0]["outcome"], "superseded");
    }

    #[tokio::test]
    async fn the_user_edits_discards_or_asks_for_changes() {
        let hub = hub();
        let a = hub.propose("c", "Claude", text("ciao"), None).unwrap();
        assert_eq!(hub.edit(&a).as_deref(), Some("ciao"));
        let b = hub.propose("c", "Claude", text("ciao"), None).unwrap();
        hub.revise(&b, "più formale");
        let c = hub.propose("c", "Claude", text("salve"), None).unwrap();
        hub.discard(&c);
        assert!(hub.cards().is_empty());
        let (events, next) = hub.wait(Some(0), Duration::from_millis(10)).await;
        let outcomes: Vec<_> = events.iter().map(|e| e["outcome"].clone()).collect();
        assert_eq!(outcomes, ["edited", "revision_requested", "discarded"]);
        assert_eq!(events[1]["feedback"], "più formale");
        // Nothing new after the cursor.
        let (none, _) = hub.wait(Some(next), Duration::from_millis(10)).await;
        assert!(none.is_empty());
    }

    #[test]
    fn a_granted_window_lets_writes_through_until_stopped() {
        let hub = hub();
        assert!(!hub.direct("c"));
        hub.grant("c", 30);
        assert!(hub.direct("c") && !hub.direct("d"));
        assert_eq!(hub.free_chats().len(), 1);
        hub.stop_free("c");
        assert!(!hub.direct("c"));
    }

    #[test]
    fn taking_a_chat_away_drops_its_proposals_and_window() {
        let hub = hub();
        hub.propose("c", "Claude", text("x"), None).unwrap();
        hub.grant("c", 10);
        hub.set_policy(Policy {
            enabled: true,
            chats: Access::Scelte,
            chosen: vec!["d".into()],
            write: true,
            ..Policy::default()
        });
        assert!(hub.cards().is_empty());
        assert!(!hub.direct("c"));
    }
}

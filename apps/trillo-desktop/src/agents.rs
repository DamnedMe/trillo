//! Agents (MCP) in the window: the server that lets an AI agent read the
//! chats the user allows (crate `trillo-mcp`), Impostazioni > Agenti, and
//! the cards of what agents propose, above the composer of their chat.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use chrono::{Local, TimeZone};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use trillo_mcp::{Access, Card, CardKind, Host, Hub, Job, Policy, Running};

use super::{Ui, post, with_ui};
use crate::engine::{AgentJob, Command};
use crate::{AgentCard, AgentChatRow, Agt, MainWindow};

/// What the agents' server asks of the app.
struct DeskHost {
    engine: Mutex<Option<Sender<Command>>>,
}

impl Host for DeskHost {
    fn run(&self, job: Job, writes: bool) -> bool {
        let engine = self.engine.lock().unwrap_or_else(|e| e.into_inner());
        engine
            .as_ref()
            .is_some_and(|tx| tx.send(Command::Agent(AgentJob { job, writes })).is_ok())
    }

    fn file_text(&self, name: &str, bytes: &[u8]) -> Option<String> {
        let reader = crate::files::reader_of(name, bytes.len() as u64)?;
        crate::files::text_of(reader, bytes)
    }

    fn changed(&self) {
        post(|ui| ui.agents_changed());
    }
}

pub struct Agents {
    host: Arc<DeskHost>,
    pub hub: Arc<Hub>,
    running: Option<Running>,
    /// The secret the running server checks.
    running_token: Option<String>,
    /// Why the server is not running, when it should.
    error: Option<String>,
    /// The cards already seen (a new one is notified).
    known: HashSet<String>,
    /// Per pane, the cards and the time window.
    cards_model: Rc<VecModel<ModelRc<AgentCard>>>,
    free_model: Rc<VecModel<SharedString>>,
    /// Redraws the time windows when one ends.
    timer: slint::Timer,
}

impl Agents {
    pub fn new(window: &MainWindow, policy: Policy) -> Self {
        let host = Arc::new(DeskHost {
            engine: Mutex::new(None),
        });
        let hub = Hub::new(host.clone(), policy);
        let cards_model = Rc::new(VecModel::<ModelRc<AgentCard>>::default());
        let free_model = Rc::new(VecModel::<SharedString>::default());
        window.set_agent_cards(ModelRc::from(cards_model.clone()));
        window.set_agent_frees(ModelRc::from(free_model.clone()));
        Self {
            host,
            hub,
            running: None,
            running_token: None,
            error: None,
            known: HashSet::new(),
            cards_model,
            free_model,
            timer: slint::Timer::default(),
        }
    }

    /// The engine (a new one after the settings of the account change).
    pub fn set_engine(&self, tx: Option<Sender<Command>>) {
        *self.host.engine.lock().unwrap_or_else(|e| e.into_inner()) = tx;
    }

    /// Starts or stops the server to match the policy. A policy turned on
    /// for the first time gets its secret here: answers it when it changed,
    /// to be saved.
    pub fn apply(&mut self, mut policy: Policy) -> Policy {
        if policy.enabled && policy.token.is_empty() {
            policy.token = trillo_mcp::new_token();
        }
        self.hub.set_policy(policy.clone());
        let wanted = policy
            .enabled
            .then_some((policy.port, policy.token.clone()));
        let current = self
            .running
            .as_ref()
            .zip(self.running_token.clone())
            .map(|(r, t)| (r.addr.port(), t));
        // A server that failed to start is tried again on every change.
        if wanted != current || (wanted.is_some() && self.running.is_none()) {
            self.running = None;
            self.running_token = None;
            self.error = None;
            if let Some((port, token)) = wanted {
                match trillo_mcp::start(Arc::clone(&self.hub), port, token.clone()) {
                    Ok(r) => {
                        tracing::info!("server per gli agenti su {}", r.url());
                        self.running = Some(r);
                        self.running_token = Some(token);
                    }
                    Err(e) => {
                        tracing::warn!("{e}");
                        self.error = Some(e.to_string());
                    }
                }
            }
        }
        policy
    }

    pub fn url(&self) -> Option<String> {
        self.running.as_ref().map(Running::url)
    }
}

/// "messaggio", "reazione"… as the card names them.
fn kind(k: CardKind) -> &'static str {
    match k {
        CardKind::Message => "messaggio",
        CardKind::Reaction => "reazione",
        CardKind::Poll => "sondaggio",
        CardKind::Vote => "voto",
        CardKind::Event => "evento",
        CardKind::Rsvp => "risposta",
        CardKind::Trillo => "trillo",
    }
}

fn card(c: &Card) -> AgentCard {
    AgentCard {
        id: c.id.clone().into(),
        chat_id: c.chat.clone().into(),
        agent: c.agent.clone().into(),
        kind: kind(c.kind).into(),
        text: c.text.clone().into(),
        about: c.about.clone().into(),
        pictures: c.pictures as i32,
        ask_minutes: c.ask_minutes as i32,
        ask_reason: c.ask_reason.clone().into(),
    }
}

fn hour(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%H:%M").to_string())
        .unwrap_or_default()
}

/// Copies text to the clipboard.
fn copy(text: String) -> bool {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .is_ok()
}

impl Ui {
    /// The proposals or the time windows changed: redraw them, and tell
    /// the user about new proposals when they are not looking.
    pub(super) fn agents_changed(&mut self) {
        let cards = self.agents.hub.cards();
        let fresh: Vec<&Card> = cards
            .iter()
            .filter(|c| !self.agents.known.contains(&c.id))
            .collect();
        for c in &fresh {
            let on_screen = self.panes.iter().any(|p| p.chat == c.chat);
            let active = crate::notify::window_active(&self.window);
            if active == Some(false) || (active.is_none() && !on_screen) {
                let title = self
                    .chats
                    .iter()
                    .find(|x| x.id == c.chat)
                    .map(|x| x.title.clone())
                    .unwrap_or_default();
                self.notify(
                    format!("{} propone un {}", c.agent, kind(c.kind)),
                    format!("{title}: {}", c.text),
                    &c.chat,
                );
            }
        }
        self.agents.known = cards.iter().map(|c| c.id.clone()).collect();
        self.refresh_agent_cards();
    }

    /// Puts the cards and the time windows of each chat on screen.
    pub(super) fn refresh_agent_cards(&mut self) {
        let cards = self.agents.hub.cards();
        let free = self.agents.hub.free_chats();
        let rows: Vec<ModelRc<AgentCard>> = self
            .panes
            .iter()
            .map(|p| {
                let mine: Vec<AgentCard> = cards
                    .iter()
                    .filter(|c| c.chat == p.chat)
                    .map(card)
                    .collect();
                ModelRc::from(Rc::new(VecModel::from(mine)))
            })
            .collect();
        self.agents.cards_model.set_vec(rows);
        let frees: Vec<SharedString> = self
            .panes
            .iter()
            .map(|p| {
                free.iter()
                    .find(|(c, _)| *c == p.chat)
                    .map(|(_, until)| hour(*until).into())
                    .unwrap_or_default()
            })
            .collect();
        self.agents.free_model.set_vec(frees);
        // Redraw when the next window ends.
        if let Some(next) = free.iter().map(|(_, u)| *u).min() {
            let wait = (next - crate::engine::now_ms()).max(0) as u64 + 500;
            self.agents.timer.start(
                slint::TimerMode::SingleShot,
                std::time::Duration::from_millis(wait),
                || {
                    with_ui(|ui| ui.refresh_agent_cards());
                },
            );
        }
    }

    /// Impostazioni > Agenti as the policy and the server stand.
    pub(super) fn refresh_agent_settings(&self) {
        let g = self.window.global::<Agt>();
        let p = &self.settings.agenti;
        g.set_enabled(p.enabled);
        g.set_port(p.port.to_string().into());
        g.set_write(p.write);
        g.set_review(p.review);
        g.set_calendar(p.calendar);
        g.set_meetings(p.meetings);
        g.set_chats(
            match p.chats {
                Access::Nessuna => "nessuna",
                Access::Scelte => "scelte",
                Access::Tutte => "tutte",
            }
            .into(),
        );
        let url = self.agents.url();
        g.set_url(url.clone().unwrap_or_default().into());
        let (status, error) = match (&self.agents.error, &url, p.enabled) {
            (_, _, false) => ("Spento: nessun agente può collegarsi.".to_string(), false),
            (Some(e), _, true) => (format!("Non avviato: {e}."), true),
            (None, Some(url), true) => (
                format!("In ascolto su {url}, solo da questo computer."),
                false,
            ),
            (None, None, true) => ("Avvio…".to_string(), false),
        };
        g.set_status(status.into());
        g.set_status_error(error);
        let mut rows: Vec<AgentChatRow> = self
            .chats
            .iter()
            .filter(|c| c.active && !c.gone)
            .map(|c| AgentChatRow {
                id: c.id.clone().into(),
                title: c.title.clone().into(),
                on: p.chosen.contains(&c.id),
            })
            .collect();
        rows.sort_by_key(|r| (!r.on, r.title.to_lowercase()));
        g.set_chat_rows(ModelRc::new(VecModel::from(rows)));
    }

    /// The user changed something on the page: saved, applied, shown.
    fn change_agents(&mut self, f: impl FnOnce(&mut Policy)) {
        let mut p = self.settings.agenti.clone();
        f(&mut p);
        self.settings.agenti = self.agents.apply(p);
        self.save_settings();
        self.refresh_agent_settings();
        self.refresh_agent_cards();
    }

    fn agents_done(&self, text: &str) {
        self.window.global::<Agt>().set_done(text.into());
    }

    /// Connects an agent: copies its command, writes its file or opens it.
    fn connect_agent(&mut self, which: &str) {
        let Some(url) = self.agents.url() else {
            self.agents_done("Accendi prima il server.");
            return;
        };
        let token = self.settings.agenti.token.clone();
        use trillo_mcp::setup;
        let done = match which {
            "claude" => {
                if copy(setup::claude_code(&url, &token)) {
                    "Comando copiato: incollalo nel terminale e premi Invio. Poi chiedi a Claude, per esempio, «cosa mi sono perso su Trillo?».".to_string()
                } else {
                    "Non riesco a copiare negli appunti.".to_string()
                }
            }
            "codex" => match codex_file() {
                Some(path) => {
                    let old = std::fs::read_to_string(&path).unwrap_or_default();
                    let new = setup::codex_config(&old, &url, &token);
                    let written = path
                        .parent()
                        .map(std::fs::create_dir_all)
                        .transpose()
                        .and_then(|_| std::fs::write(&path, new));
                    match written {
                        Ok(()) => format!("Aggiunto a {}: riapri Codex.", path.display()),
                        Err(e) => format!("Non riesco a scrivere {}: {e}", path.display()),
                    }
                }
                None => "Cartella di Codex non trovata.".to_string(),
            },
            "cursor" | "vscode" => {
                let link = if which == "cursor" {
                    setup::cursor_link(&url, &token)
                } else {
                    setup::vscode_link(&url, &token)
                };
                match crate::stickers::open_url(&link) {
                    Ok(()) => {
                        "Conferma l'aggiunta di Trillo nella finestra che si è aperta.".to_string()
                    }
                    Err(_) => {
                        "Non si è aperto: è installato? Altrimenti usa «Copia JSON».".to_string()
                    }
                }
            }
            "json" => {
                if copy(setup::json(&url, &token)) {
                    "Configurazione copiata: incollala nelle impostazioni MCP del tuo agente."
                        .to_string()
                } else {
                    "Non riesco a copiare negli appunti.".to_string()
                }
            }
            _ => {
                if copy(token) {
                    "Codice copiato. Non condividerlo: chi lo ha legge le chat che hai scelto."
                        .to_string()
                } else {
                    "Non riesco a copiare negli appunti.".to_string()
                }
            }
        };
        self.agents_done(&done);
    }

    /// The text of a proposal goes into the composer of its chat.
    fn take_proposal(&mut self, id: &str) {
        let Some(chat) = self
            .agents
            .hub
            .cards()
            .into_iter()
            .find(|c| c.id == id)
            .map(|c| c.chat)
        else {
            return;
        };
        let Some(text) = self.agents.hub.edit(id) else {
            return;
        };
        if let Some(pane) = self.panes.iter().position(|p| p.chat == chat) {
            self.window.set_fill_text(text.into());
            self.window.set_fill_pane(pane as i32);
            self.window.set_fill_seq(self.window.get_fill_seq() + 1);
        }
    }
}

/// Codex's settings file.
fn codex_file() -> Option<std::path::PathBuf> {
    match std::env::var_os("CODEX_HOME") {
        Some(home) => Some(std::path::PathBuf::from(home).join("config.toml")),
        None => dirs::home_dir().map(|h| h.join(".codex").join("config.toml")),
    }
}

pub fn wire(w: &MainWindow) {
    let g = w.global::<Agt>();
    g.on_approve(|id, grant| {
        with_ui(|ui| ui.agents.hub.approve(&id, grant));
    });
    g.on_discard(|id| {
        with_ui(|ui| ui.agents.hub.discard(&id));
    });
    g.on_edit(|id| {
        with_ui(|ui| ui.take_proposal(&id));
    });
    g.on_revise(|id, feedback| {
        with_ui(|ui| ui.agents.hub.revise(&id, &feedback));
    });
    g.on_stop_free(|chat| {
        with_ui(|ui| ui.agents.hub.stop_free(&chat));
    });
    g.on_set_enabled(|on| {
        with_ui(|ui| ui.change_agents(|p| p.enabled = on));
    });
    g.on_set_chats(|which| {
        with_ui(|ui| {
            ui.change_agents(|p| {
                p.chats = match which.as_str() {
                    "tutte" => Access::Tutte,
                    "scelte" => Access::Scelte,
                    _ => Access::Nessuna,
                }
            })
        });
    });
    g.on_set_chat(|chat, on| {
        with_ui(|ui| {
            ui.change_agents(|p| {
                p.chosen.retain(|c| c.as_str() != chat.as_str());
                if on {
                    p.chosen.push(chat.to_string());
                }
            })
        });
    });
    g.on_set_write(|on| {
        with_ui(|ui| ui.change_agents(|p| p.write = on));
    });
    g.on_set_review(|on| {
        with_ui(|ui| ui.change_agents(|p| p.review = on));
    });
    g.on_set_calendar(|on| {
        with_ui(|ui| ui.change_agents(|p| p.calendar = on));
    });
    g.on_set_meetings(|on| {
        with_ui(|ui| ui.change_agents(|p| p.meetings = on));
    });
    g.on_set_port(|text| {
        with_ui(|ui| match text.trim().parse::<u16>() {
            Ok(port) if port >= 1024 => ui.change_agents(|p| p.port = port),
            _ => {
                ui.agents_done("La porta è un numero da 1024 a 65535.");
                ui.refresh_agent_settings();
            }
        });
    });
    g.on_connect(|which| {
        with_ui(|ui| ui.connect_agent(&which));
    });
    g.on_new_token(|| {
        with_ui(|ui| {
            ui.change_agents(|p| p.token = trillo_mcp::new_token());
            ui.agents_done("Nuovo codice pronto: ricollega i tuoi agenti.");
        });
    });
}

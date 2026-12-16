//! The calendar tab, the "next meeting" widget, the event card and
//! "Programma riunione": turns the engine's events into the `Cal` global.
//!
//! Times are shown in the computer's time zone; events travel as instants
//! (milliseconds since the epoch), so colleagues abroad see their own time.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::{
    Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike, Weekday,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use trillo_core::calendar::{self as cal, CalendarEvent};
use trillo_core::content::{EventInfo, Rsvp};
use trillo_core::store::{ChatSummary, User};
use trillo_protocol::api::ChatKind;

use crate::chat::{hue, initials};
use crate::{
    AgendaItem, Attendee, Cal, CalDay, CalEvent, DayChip, EventDetail, MainWindow, MonthCell,
    PlanChat, Slot, Suggestion,
};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY_MS: i64 = 24 * HOUR;
/// "Entra" works from this long before the start.
const JOIN_EARLY: i64 = 10 * MINUTE;
/// The planner's grid: half hours from 08:00 to 19:30.
const FIRST_SLOT_MIN: u32 = 8 * 60;
const SLOTS: usize = 24;
const SLOT_MIN: i64 = 30;
pub const DURATIONS: [i64; 5] = [15, 30, 45, 60, 90];
pub const REMINDERS: [u32; 5] = [0, 5, 10, 15, 30];
/// Days offered by the planner.
const PLAN_DAYS: usize = 7;

const WEEKDAYS: [&str; 7] = ["lun", "mar", "mer", "gio", "ven", "sab", "dom"];
const WEEKDAYS_LONG: [&str; 7] = [
    "lunedì",
    "martedì",
    "mercoledì",
    "giovedì",
    "venerdì",
    "sabato",
    "domenica",
];
pub const MONTHS: [&str; 12] = [
    "gennaio",
    "febbraio",
    "marzo",
    "aprile",
    "maggio",
    "giugno",
    "luglio",
    "agosto",
    "settembre",
    "ottobre",
    "novembre",
    "dicembre",
];
const MONTHS_SHORT: [&str; 12] = [
    "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Day,
    Week,
    Month,
}

/// What the calendar needs to know about people and chats.
pub struct Ctx<'a> {
    pub me: &'a str,
    pub users: &'a HashMap<String, User>,
    pub chats: &'a [ChatSummary],
}

impl Ctx<'_> {
    fn name(&self, id: &str) -> String {
        if id == self.me {
            return "Tu".into();
        }
        self.users
            .get(id)
            .map(|u| u.name.clone())
            .unwrap_or_else(|| "Collega".into())
    }

    fn chat_title(&self, chat: &str) -> String {
        self.chats
            .iter()
            .find(|c| c.id == chat)
            .map(|c| c.title.clone())
            .unwrap_or_else(|| "Chat".into())
    }
}

struct Plan {
    /// The event being moved (chat, id), or a new one.
    editing: Option<(String, String)>,
    /// The chats offered, in order.
    chats: Vec<String>,
    days: Vec<NaiveDate>,
    day: usize,
    /// The first half hour of the meeting.
    slot: Option<usize>,
}

pub struct Calendar {
    view: View,
    anchor: NaiveDate,
    events: Vec<CalendarEvent>,
    upcoming: Vec<CalendarEvent>,
    requested: (i64, i64),
    plan: Option<Plan>,
    /// The event on the card (chat, id).
    detail: Option<(String, String)>,
    /// A copy of the event on the card, when it came from a chat bubble.
    detail_copy: Option<CalendarEvent>,
    /// Reminders already shown ("event:start"), kept in `reminded_file` so a
    /// restart does not ring them again.
    reminded: HashSet<String>,
    reminded_file: Option<PathBuf>,
    timer: slint::Timer,
    /// Calls of the call history, drawn among the events (id "call:…"),
    /// with their kind (1 answered or unknown, 2 missed or no answer) and
    /// what the block says under the name.
    calls: Vec<CallBlock>,
}

/// A call drawn in the calendar.
pub struct CallBlock {
    pub event: CalendarEvent,
    pub kind: i32,
    pub label: String,
}

/// The id of the block of a call (the id of the message that announced it).
pub const CALL_PREFIX: &str = "call:";

impl Calendar {
    pub fn new() -> Self {
        Self {
            view: View::Week,
            anchor: today(),
            events: vec![],
            upcoming: vec![],
            requested: (0, 0),
            plan: None,
            detail: None,
            detail_copy: None,
            calls: vec![],
            reminded: HashSet::new(),
            reminded_file: None,
            timer: slint::Timer::default(),
        }
    }

    /// Remembers the reminders shown in `file`, across restarts.
    pub fn remember_reminders(mut self, file: PathBuf) -> Self {
        let old = now_ms() - DAY_MS;
        self.reminded = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter(|l| reminder_start(l).is_some_and(|start| start > old))
            .map(str::to_string)
            .collect();
        self.reminded_file = Some(file);
        self
    }

    fn save_reminders(&self) {
        let Some(file) = &self.reminded_file else {
            return;
        };
        let mut lines: Vec<&str> = self.reminded.iter().map(String::as_str).collect();
        lines.sort_unstable();
        if let Err(e) = std::fs::write(file, lines.join("\n")) {
            tracing::debug!("promemoria non salvati: {e}");
        }
    }

    /// Starts the clock that moves the red line, refreshes "tra 5 min" and
    /// fires reminders.
    pub fn start(&self, tick: impl Fn() + 'static) {
        self.timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(20),
            tick,
        );
    }

    /// The days the engine should send: what is on screen and what the
    /// planner shows. `None` when the engine already has them.
    pub fn wanted_range(&mut self) -> Option<(i64, i64)> {
        let (mut from, mut to) = self.view_range();
        if let Some(p) = &self.plan {
            from = from.min(day_start(p.days[0]));
            to = to.max(day_start(
                *p.days.last().unwrap_or(&p.days[0]) + Duration::days(1),
            ));
        }
        // Keep a margin so small moves need no new query.
        from = from.min(day_start(today()) - 7 * 24 * HOUR);
        let (have_from, have_to) = self.requested;
        if from >= have_from && to <= have_to {
            return None;
        }
        self.requested = (from - 14 * 24 * HOUR, to + 28 * 24 * HOUR);
        Some(self.requested)
    }

    fn view_range(&self) -> (i64, i64) {
        let (first, days) = self.view_days();
        (
            day_start(first),
            day_start(first + Duration::days(days as i64)),
        )
    }

    /// The first day shown and how many.
    fn view_days(&self) -> (NaiveDate, usize) {
        match self.view {
            View::Day => (self.anchor, 1),
            View::Week => (monday_of(self.anchor), 7),
            View::Month => {
                let first = self.anchor.with_day(1).unwrap_or(self.anchor);
                (monday_of(first), 42)
            }
        }
    }

    // ---- data from the engine ------------------------------------------------

    pub fn set_events(
        &mut self,
        w: &MainWindow,
        ctx: &Ctx,
        events: Vec<CalendarEvent>,
        upcoming: Vec<CalendarEvent>,
    ) {
        let changed = events != self.events || upcoming != self.upcoming;
        self.events = events;
        self.upcoming = upcoming;
        if changed {
            self.refresh(w, ctx);
        }
    }

    /// The calls of the call history, to draw among the events.
    pub fn set_calls(&mut self, w: &MainWindow, ctx: &Ctx, calls: Vec<CallBlock>) {
        self.calls = calls;
        self.refresh_view(w, ctx);
    }

    /// Rebuilds everything the calendar shows.
    pub fn refresh(&mut self, w: &MainWindow, ctx: &Ctx) {
        self.refresh_view(w, ctx);
        self.refresh_side(w, ctx);
        if self.detail.is_some() {
            self.refresh_detail(w, ctx);
        }
        if self.plan.is_some() {
            self.refresh_plan(w, ctx);
        }
    }

    fn find(&self, chat: &str, id: &str) -> Option<&CalendarEvent> {
        self.events
            .iter()
            .chain(self.upcoming.iter())
            .find(|e| e.chat_id == chat && e.id == id)
            .or(self
                .detail_copy
                .as_ref()
                .filter(|e| e.chat_id == chat && e.id == id))
    }

    // ---- navigation ------------------------------------------------------------

    pub fn set_view(&mut self, w: &MainWindow, ctx: &Ctx, view: i32) {
        self.view = match view {
            0 => View::Day,
            2 => View::Month,
            _ => View::Week,
        };
        self.refresh_view(w, ctx);
    }

    pub fn step(&mut self, w: &MainWindow, ctx: &Ctx, dir: i32) {
        self.anchor = match (dir, self.view) {
            (0, _) => today(),
            (d, View::Day) => self.anchor + Duration::days(d as i64),
            (d, View::Week) => self.anchor + Duration::days(7 * d as i64),
            (d, View::Month) => add_months(self.anchor, d),
        };
        self.refresh_view(w, ctx);
    }

    /// A click on a day of the month view: that day, in the day view.
    pub fn show_day(&mut self, w: &MainWindow, ctx: &Ctx, cell: usize) {
        let (first, _) = self.view_days();
        self.anchor = first + Duration::days(cell as i64);
        self.view = View::Day;
        self.refresh_view(w, ctx);
    }

    /// The day of a column (week/day) or a cell (month).
    pub fn day_of(&self, index: usize) -> NaiveDate {
        let (first, _) = self.view_days();
        first + Duration::days(index as i64)
    }

    fn refresh_view(&self, w: &MainWindow, ctx: &Ctx) {
        let g = w.global::<Cal>();
        g.set_view(match self.view {
            View::Day => 0,
            View::Week => 1,
            View::Month => 2,
        });
        let now = now_ms();
        let today = today();
        let (first, count) = self.view_days();
        g.set_title(view_title(self.view, self.anchor, first).into());
        if self.view == View::Month {
            let month = self.anchor.month();
            let cells: Vec<MonthCell> = (0..count)
                .map(|i| {
                    let day = first + Duration::days(i as i64);
                    let all: Vec<CalEvent> = self
                        .events_on(day)
                        .into_iter()
                        .map(|e| self.block(ctx, e, now, 0, 1, day))
                        .collect();
                    let shown = all.len().min(3);
                    MonthCell {
                        number: day.day().to_string().into(),
                        in_month: day.month() == month,
                        today: day == today,
                        more: (all.len() - shown) as i32,
                        events: ModelRc::new(VecModel::from(all[..shown].to_vec())),
                    }
                })
                .collect();
            g.set_month(ModelRc::new(VecModel::from(cells)));
            g.set_now_day(-1);
            return;
        }
        let days: Vec<CalDay> = (0..count)
            .map(|i| {
                let day = first + Duration::days(i as i64);
                let list = self.events_on(day);
                let lanes = lanes(&list, day);
                CalDay {
                    label: WEEKDAYS[day.weekday().num_days_from_monday() as usize].into(),
                    number: day.day().to_string().into(),
                    today: day == today,
                    events: ModelRc::new(VecModel::from(
                        list.iter()
                            .zip(lanes)
                            .map(|(e, (lane, n, wide))| {
                                let mut item = self.block(ctx, e, now, lane, n, day);
                                item.span = wide;
                                item
                            })
                            .collect::<Vec<_>>(),
                    )),
                }
            })
            .collect();
        g.set_days(ModelRc::new(VecModel::from(days)));
        let column = (today - first).num_days();
        if (0..count as i64).contains(&column) {
            g.set_now_day(column as i32);
            let t = Local::now().time();
            g.set_now_hours(hours_of(t));
        } else {
            g.set_now_day(-1);
        }
    }

    /// An event, or a call, as drawn.
    fn block(
        &self,
        ctx: &Ctx,
        e: &CalendarEvent,
        now: i64,
        lane: i32,
        lanes: i32,
        day: NaiveDate,
    ) -> CalEvent {
        let mut item = cal_event(ctx, e, now, lane, lanes, day);
        if let Some(call) = self.calls.iter().find(|c| c.event.id == e.id) {
            item.call = call.kind;
            item.time = call.label.clone().into();
            item.answer = 1;
            item.past = false;
        }
        item
    }

    fn events_on(&self, day: NaiveDate) -> Vec<&CalendarEvent> {
        let (from, to) = (day_start(day), day_start(day + Duration::days(1)));
        let mut list: Vec<&CalendarEvent> = self
            .events
            .iter()
            .chain(self.calls.iter().map(|c| &c.event))
            .filter(|e| e.overlaps(from, to))
            .collect();
        list.sort_by_key(|e| (e.info.start_ms, -(e.info.end_ms)));
        list
    }

    // ---- side: next meeting, agenda --------------------------------------------

    fn refresh_side(&self, w: &MainWindow, ctx: &Ctx) {
        let g = w.global::<Cal>();
        let now = now_ms();
        let next = self.upcoming.iter().find(|e| e.info.end_ms > now);
        g.set_has_next(next.is_some());
        if let Some(e) = next {
            g.set_next(cal_event(ctx, e, now, 0, 1, local_date(e.info.start_ms)));
            g.set_next_when(next_when(&e.info, now).into());
            g.set_next_chat(ctx.chat_title(&e.chat_id).into());
            g.set_next_joinable(joinable(&e.info, now));
        }
        let mut last_day = None;
        let agenda: Vec<AgendaItem> = self
            .upcoming
            .iter()
            .filter(|e| e.info.end_ms > now)
            .take(12)
            .map(|e| {
                let day = local_date(e.info.start_ms);
                let label = if last_day == Some(day) {
                    String::new()
                } else {
                    day_label(day).to_uppercase()
                };
                last_day = Some(day);
                AgendaItem {
                    day: label.into(),
                    event: cal_event(ctx, e, now, 0, 1, day),
                }
            })
            .collect();
        g.set_agenda(ModelRc::new(VecModel::from(agenda)));
    }

    /// Every 20 seconds: the red line, "tra 5 min", and reminders due.
    /// Returns the reminders to show (title, text, chat, event).
    pub fn tick(&mut self, w: &MainWindow, ctx: &Ctx) -> Vec<(String, String, String, String)> {
        self.refresh_side(w, ctx);
        let g = w.global::<Cal>();
        if g.get_now_day() >= 0 {
            g.set_now_hours(hours_of(Local::now().time()));
        }
        let now = now_ms();
        let mut due = vec![];
        for e in &self.upcoming {
            let r = e.info.reminder_min as i64 * MINUTE;
            if r == 0 || now < e.info.start_ms - r || now >= e.info.start_ms {
                continue;
            }
            if !self
                .reminded
                .insert(format!("{}:{}", e.id, e.info.start_ms))
            {
                continue;
            }
            let minutes = ((e.info.start_ms - now) as f64 / MINUTE as f64).ceil() as i64;
            let title = match minutes {
                ..=1 => format!("Sta per iniziare: {}", e.info.title),
                m => format!("Tra {m} minuti: {}", e.info.title),
            };
            let body = format!("{} · {}", time_span(&e.info), ctx.chat_title(&e.chat_id));
            due.push((title, body, e.chat_id.clone(), e.id.clone()));
        }
        if !due.is_empty() {
            self.save_reminders();
        }
        due
    }

    // ---- the event card ----------------------------------------------------------

    pub fn open_detail(
        &mut self,
        w: &MainWindow,
        ctx: &Ctx,
        chat: &str,
        id: &str,
        copy: Option<CalendarEvent>,
    ) {
        self.detail = Some((chat.to_string(), id.to_string()));
        self.detail_copy = copy;
        self.refresh_detail(w, ctx);
        let g = w.global::<Cal>();
        g.set_cancel_asked(false);
        g.set_detail_open(self.find(chat, id).is_some());
    }

    pub fn detail(&self) -> Option<(String, String)> {
        self.detail.clone()
    }

    pub fn close_detail(&mut self, w: &MainWindow) {
        self.detail = None;
        self.detail_copy = None;
        w.global::<Cal>().set_detail_open(false);
    }

    fn refresh_detail(&self, w: &MainWindow, ctx: &Ctx) {
        let Some((chat, id)) = &self.detail else {
            return;
        };
        let Some(e) = self.find(chat, id) else {
            return;
        };
        let now = now_ms();
        let mut people: Vec<Attendee> = e
            .invited
            .iter()
            .map(|u| Attendee {
                name: ctx.name(u).into(),
                initials: initials(&ctx.name(u)).into(),
                hue: hue(u),
                answer: answer_code(e.answer_of(u)),
                organizer: *u == e.creator,
            })
            .collect();
        people.sort_by_key(|p| (!p.organizer, p.answer == 0, p.answer, p.name.clone()));
        let detail = EventDetail {
            chat: e.chat_id.clone().into(),
            id: e.id.clone().into(),
            title: e.info.title.clone().into(),
            when: format!(
                "{} · {}",
                long_date(local_date(e.info.start_ms)),
                time_span(&e.info)
            )
            .into(),
            chat_title: ctx.chat_title(&e.chat_id).into(),
            notes: e.info.notes.clone().into(),
            reminder: match e.info.reminder_min {
                0 => String::new(),
                m => format!("Promemoria con trillo {m} minuti prima"),
            }
            .into(),
            online: e.info.online,
            joinable: joinable(&e.info, now) && !e.cancelled,
            mine: e.creator == ctx.me,
            cancelled: e.cancelled,
            answer: answer_code(e.answer_of(ctx.me)),
            counts: counts(e).into(),
            hue: hue(&e.chat_id),
            people: ModelRc::new(VecModel::from(people)),
        };
        w.global::<Cal>().set_detail(detail);
    }

    // ---- programma riunione --------------------------------------------------------

    /// Opens the planner: on `day` at `minutes` past midnight if given, for
    /// `chat` if given (otherwise the team chat).
    pub fn open_plan(
        &mut self,
        w: &MainWindow,
        ctx: &Ctx,
        day: Option<NaiveDate>,
        minutes: Option<u32>,
        chat: Option<&str>,
    ) {
        let mut chats: Vec<&ChatSummary> = ctx.chats.iter().filter(|c| c.active).collect();
        chats.sort_by_key(|c| {
            (
                c.kind != ChatKind::Team,
                c.kind == ChatKind::Direct,
                -c.last_at,
            )
        });
        let chats: Vec<String> = chats.iter().map(|c| c.id.clone()).collect();
        let today = today();
        let start = day.unwrap_or(today).max(today);
        let days = plan_days(start);
        let slot = minutes.and_then(slot_of);
        let index = chat
            .and_then(|c| chats.iter().position(|x| x == c))
            .unwrap_or(0);
        let g = w.global::<Cal>();
        g.set_plan_title(SharedString::new());
        g.set_plan_notes(SharedString::new());
        g.set_plan_chat(index as i32);
        g.set_plan_duration(3);
        g.set_plan_online(true);
        g.set_plan_reminder(2);
        g.set_plan_editing(false);
        self.plan = Some(Plan {
            editing: None,
            chats,
            days,
            day: 0,
            slot,
        });
        self.refresh_plan(w, ctx);
        g.set_plan_open(true);
    }

    /// Opens the planner on the event of the card, to move it.
    pub fn edit_detail(&mut self, w: &MainWindow, ctx: &Ctx) {
        let Some(e) = self
            .detail
            .as_ref()
            .and_then(|(c, i)| self.find(c, i))
            .cloned()
        else {
            return;
        };
        let start = local(e.info.start_ms);
        let days = plan_days(start.date_naive().max(today()));
        let day = days
            .iter()
            .position(|d| *d == start.date_naive())
            .unwrap_or(0);
        let minutes = start.time().num_seconds_from_midnight() / 60;
        let length = (e.info.end_ms - e.info.start_ms) / MINUTE;
        let g = w.global::<Cal>();
        g.set_plan_title(e.info.title.clone().into());
        g.set_plan_notes(e.info.notes.clone().into());
        g.set_plan_duration(
            DURATIONS
                .iter()
                .position(|d| *d >= length)
                .unwrap_or(DURATIONS.len() - 1) as i32,
        );
        g.set_plan_online(e.info.online);
        g.set_plan_reminder(
            REMINDERS
                .iter()
                .position(|r| *r >= e.info.reminder_min)
                .unwrap_or(0) as i32,
        );
        g.set_plan_editing(true);
        g.set_plan_chat(0);
        self.plan = Some(Plan {
            editing: Some((e.chat_id.clone(), e.id.clone())),
            chats: vec![e.chat_id.clone()],
            days,
            day,
            slot: slot_of(minutes),
        });
        self.close_detail(w);
        self.refresh_plan(w, ctx);
        g.set_plan_open(true);
    }

    pub fn close_plan(&mut self, w: &MainWindow) {
        self.plan = None;
        w.global::<Cal>().set_plan_open(false);
    }

    pub fn pick_day(&mut self, w: &MainWindow, ctx: &Ctx, day: usize) {
        if let Some(p) = &mut self.plan {
            p.day = day.min(p.days.len() - 1);
        }
        self.refresh_plan(w, ctx);
    }

    pub fn pick_slot(&mut self, w: &MainWindow, ctx: &Ctx, slot: usize) {
        if let Some(p) = &mut self.plan {
            p.slot = Some(slot.min(SLOTS - 1));
        }
        self.refresh_plan(w, ctx);
    }

    /// The meeting as planned: (chat, event being moved, details).
    pub fn planned(&self, w: &MainWindow) -> Option<(String, Option<String>, EventInfo)> {
        let p = self.plan.as_ref()?;
        let g = w.global::<Cal>();
        let (start, end) = self.plan_times(w)?;
        let chat = match &p.editing {
            Some((chat, _)) => chat.clone(),
            None => p.chats.get(g.get_plan_chat() as usize)?.clone(),
        };
        let info = EventInfo {
            title: g.get_plan_title().trim().to_string(),
            start_ms: start,
            end_ms: end,
            notes: g.get_plan_notes().trim().to_string(),
            online: g.get_plan_online(),
            reminder_min: REMINDERS
                [(g.get_plan_reminder().max(0) as usize).min(REMINDERS.len() - 1)],
        };
        cal::valid(&info).then(|| (chat, p.editing.as_ref().map(|(_, id)| id.clone()), info))
    }

    fn plan_times(&self, w: &MainWindow) -> Option<(i64, i64)> {
        let p = self.plan.as_ref()?;
        let slot = p.slot?;
        let start = slot_start(p.days[p.day], slot)?;
        Some((start, start + self.plan_length(w)))
    }

    fn plan_length(&self, w: &MainWindow) -> i64 {
        let i = w.global::<Cal>().get_plan_duration().max(0) as usize;
        DURATIONS[i.min(DURATIONS.len() - 1)] * MINUTE
    }

    pub fn refresh_plan(&self, w: &MainWindow, ctx: &Ctx) {
        let Some(p) = &self.plan else { return };
        let g = w.global::<Cal>();
        let now = now_ms();
        let chat_id = match &p.editing {
            Some((chat, _)) => Some(chat.clone()),
            None => p.chats.get(g.get_plan_chat().max(0) as usize).cloned(),
        };
        let people: Vec<String> = chat_id
            .as_ref()
            .and_then(|id| ctx.chats.iter().find(|c| &c.id == id))
            .map(|c| c.members.clone())
            .unwrap_or_default();
        let others: Vec<String> = people.iter().filter(|u| *u != ctx.me).cloned().collect();
        let skip = p.editing.as_ref().map(|(_, id)| id.as_str());
        let me = vec![ctx.me.to_string()];

        let chats: Vec<PlanChat> = p
            .chats
            .iter()
            .filter_map(|id| ctx.chats.iter().find(|c| &c.id == id))
            .map(|c| PlanChat {
                id: c.id.clone().into(),
                title: c.title.clone().into(),
                initials: initials(&c.title).into(),
                hue: hue(&c.id),
                group: c.kind != ChatKind::Direct,
                people: match c.members.len() {
                    1 => "solo tu".to_string(),
                    n => format!("{n} persone"),
                }
                .into(),
            })
            .collect();
        g.set_plan_chats(ModelRc::new(VecModel::from(chats)));

        let chips: Vec<DayChip> = p
            .days
            .iter()
            .enumerate()
            .map(|(i, d)| DayChip {
                label: if *d == today() {
                    "oggi".into()
                } else {
                    WEEKDAYS[d.weekday().num_days_from_monday() as usize].into()
                },
                number: format!("{} {}", d.day(), MONTHS_SHORT[d.month0() as usize]).into(),
                selected: i == p.day,
                busy: self.busy_count(*d, ctx.me, skip) as i32,
            })
            .collect();
        g.set_plan_days(ModelRc::new(VecModel::from(chips)));

        let length = self.plan_length(w);
        let day = p.days[p.day];
        let chosen = p
            .slot
            .and_then(|s| slot_start(day, s))
            .map(|s| (s, s + length));
        let slots: Vec<Slot> = (0..SLOTS)
            .map(|i| {
                let start = slot_start(day, i).unwrap_or(0);
                let end = start + SLOT_MIN * MINUTE;
                let state = if !cal::conflicts(&self.events, &me, start, end, skip).is_empty() {
                    2
                } else if !cal::conflicts(&self.events, &others, start, end, skip).is_empty() {
                    1
                } else {
                    0
                };
                Slot {
                    label: slot_label(i).into(),
                    state,
                    chosen: chosen.is_some_and(|(a, b)| start < b && a < end),
                    start: p.slot == Some(i),
                    past: end <= now,
                }
            })
            .collect();
        g.set_plan_slots(ModelRc::new(VecModel::from(slots)));

        // Up to three starts free for everybody, from the chosen day on, at
        // least an hour apart.
        let mut suggestions: Vec<Suggestion> = vec![];
        let day_end = |d: NaiveDate| slot_start(d, SLOTS - 1).unwrap_or(0) + SLOT_MIN * MINUTE;
        'days: for (di, d) in p.days.iter().enumerate().skip(p.day) {
            for si in 0..SLOTS {
                let Some(start) = slot_start(*d, si) else {
                    continue;
                };
                let end = start + length;
                let spaced = suggestions
                    .last()
                    .is_none_or(|l| l.day != di as i32 || si as i32 - l.slot >= 2);
                if start < now || end > day_end(*d) || !spaced {
                    continue;
                }
                if cal::conflicts(&self.events, &people, start, end, skip).is_empty() {
                    let label = if di == p.day {
                        slot_label(si)
                    } else {
                        format!("{} {}", day_label(*d), slot_label(si))
                    };
                    suggestions.push(Suggestion {
                        label: label.into(),
                        day: di as i32,
                        slot: si as i32,
                    });
                    if suggestions.len() == 3 {
                        break 'days;
                    }
                }
            }
        }
        g.set_plan_suggestions(ModelRc::new(VecModel::from(suggestions)));

        let conflict = match chosen {
            Some((a, b)) => conflict_text(ctx, &cal::conflicts(&self.events, &people, a, b, skip)),
            None => String::new(),
        };
        g.set_plan_conflict(conflict.into());
        g.set_plan_when(
            match chosen {
                Some((a, b)) => format!(
                    "{} · {} – {}",
                    long_date(day),
                    local(a).format("%H:%M"),
                    local(b).format("%H:%M")
                ),
                None => "Scegli un orario".into(),
            }
            .into(),
        );
        let past = chosen.is_some_and(|(a, _)| a < now - 5 * MINUTE);
        g.set_plan_ready(
            chosen.is_some() && !past && !g.get_plan_title().trim().is_empty() && chat_id.is_some(),
        );
    }

    fn busy_count(&self, day: NaiveDate, me: &str, skip: Option<&str>) -> usize {
        let (from, to) = (day_start(day), day_start(day + Duration::days(1)));
        self.events
            .iter()
            .filter(|e| Some(e.id.as_str()) != skip && e.overlaps(from, to) && e.occupies(me))
            .count()
    }
}

// ---- pure helpers (tested below) -----------------------------------------------

fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

fn local(ms: i64) -> chrono::DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now)
}

fn local_date(ms: i64) -> NaiveDate {
    local(ms).date_naive()
}

/// Midnight of a local day, in milliseconds (the first valid instant on
/// days when the clocks change).
fn day_start(day: NaiveDate) -> i64 {
    at_local(day.and_time(NaiveTime::MIN))
}

fn at_local(t: NaiveDateTime) -> i64 {
    Local
        .from_local_datetime(&t)
        .earliest()
        .or_else(|| {
            Local
                .from_local_datetime(&(t + Duration::hours(1)))
                .earliest()
        })
        .map(|d| d.timestamp_millis())
        .unwrap_or(0)
}

fn monday_of(day: NaiveDate) -> NaiveDate {
    day - Duration::days(day.weekday().num_days_from_monday() as i64)
}

fn add_months(day: NaiveDate, months: i32) -> NaiveDate {
    let total = day.year() * 12 + day.month0() as i32 + months;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
    NaiveDate::from_ymd_opt(y, m, 1).unwrap_or(day)
}

/// Seven working days from `start` (the start itself always included).
fn plan_days(start: NaiveDate) -> Vec<NaiveDate> {
    let mut days = vec![start];
    let mut d = start;
    while days.len() < PLAN_DAYS {
        d += Duration::days(1);
        if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            days.push(d);
        }
    }
    days
}

fn slot_of(minutes: u32) -> Option<usize> {
    let m = minutes.checked_sub(FIRST_SLOT_MIN)?;
    let i = (m / SLOT_MIN as u32) as usize;
    (i < SLOTS).then_some(i)
}

fn slot_start(day: NaiveDate, slot: usize) -> Option<i64> {
    let minutes = FIRST_SLOT_MIN + slot as u32 * SLOT_MIN as u32;
    let t = NaiveTime::from_hms_opt(minutes / 60, minutes % 60, 0)?;
    Some(at_local(day.and_time(t)))
}

fn slot_label(slot: usize) -> String {
    let minutes = FIRST_SLOT_MIN as usize + slot * SLOT_MIN as usize;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Where each event of one day goes when some overlap: (lane, lanes in
/// its group, lanes it can stretch over to the right).
fn lanes(events: &[&CalendarEvent], day: NaiveDate) -> Vec<(i32, i32, i32)> {
    let (from, to) = (day_start(day), day_start(day + Duration::days(1)));
    // At least 20 minutes, as drawn.
    let span = |e: &CalendarEvent| {
        let start = e.info.start_ms.max(from);
        (start, e.info.end_ms.min(to).max(start + 20 * MINUTE))
    };
    let mut out = vec![(0, 1, 1); events.len()];
    let mut group: Vec<usize> = vec![];
    let mut lane_ends: Vec<i64> = vec![];
    let mut group_end = i64::MIN;
    let close =
        |group: &mut Vec<usize>, lane_ends: &mut Vec<i64>, out: &mut Vec<(i32, i32, i32)>| {
            let n = lane_ends.len().max(1) as i32;
            for &g in group.iter() {
                let (a, b) = span(events[g]);
                let lane = out[g].0;
                // Stretch right up to the next lane taken at the same time.
                let next = group
                    .iter()
                    .filter(|&&o| o != g && out[o].0 > lane)
                    .filter(|&&o| {
                        let (c, d) = span(events[o]);
                        c < b && a < d
                    })
                    .map(|&o| out[o].0)
                    .min()
                    .unwrap_or(n);
                out[g].1 = n;
                out[g].2 = next - lane;
            }
            group.clear();
            lane_ends.clear();
        };
    for (i, e) in events.iter().enumerate() {
        let (start, end) = span(e);
        if start >= group_end && !group.is_empty() {
            close(&mut group, &mut lane_ends, &mut out);
        }
        let lane = match lane_ends.iter().position(|&l| l <= start) {
            Some(l) => {
                lane_ends[l] = end;
                l
            }
            None => {
                lane_ends.push(end);
                lane_ends.len() - 1
            }
        };
        out[i].0 = lane as i32;
        group.push(i);
        group_end = if group.len() == 1 {
            end
        } else {
            group_end.max(end)
        };
    }
    close(&mut group, &mut lane_ends, &mut out);
    out
}

fn cal_event(
    ctx: &Ctx,
    e: &CalendarEvent,
    now: i64,
    lane: i32,
    lanes: i32,
    day: NaiveDate,
) -> CalEvent {
    let (from, to) = (day_start(day), day_start(day + Duration::days(1)));
    let start = e.info.start_ms.max(from);
    let end = e.info.end_ms.min(to);
    CalEvent {
        chat: e.chat_id.clone().into(),
        id: e.id.clone().into(),
        title: e.info.title.clone().into(),
        time: time_span(&e.info).into(),
        top: ((start - from) as f64 / HOUR as f64) as f32,
        hours: ((end - start).max(0) as f64 / HOUR as f64) as f32,
        lane,
        lanes,
        span: 1,
        hue: hue(&e.chat_id),
        cancelled: e.cancelled,
        answer: answer_code(e.answer_of(ctx.me)),
        online: e.info.online,
        past: e.info.end_ms <= now,
        call: 0,
    }
}

pub fn answer_code(a: Option<Rsvp>) -> i32 {
    match a {
        None => 0,
        Some(Rsvp::Yes) => 1,
        Some(Rsvp::Maybe) => 2,
        Some(Rsvp::No) => 3,
    }
}

pub fn answer_of_code(code: i32) -> Option<Rsvp> {
    match code {
        1 => Some(Rsvp::Yes),
        2 => Some(Rsvp::Maybe),
        3 => Some(Rsvp::No),
        _ => None,
    }
}

/// "2 sì · 1 forse · 1 da rispondere".
pub fn counts(e: &CalendarEvent) -> String {
    let (yes, maybe, no) = e.counts();
    let waiting = e.invited.len().saturating_sub((yes + maybe + no) as usize);
    let mut parts = vec![format!("{yes} sì")];
    if maybe > 0 {
        parts.push(format!("{maybe} forse"));
    }
    if no > 0 {
        parts.push(format!("{no} no"));
    }
    if waiting > 0 {
        parts.push(format!("{waiting} da rispondere"));
    }
    parts.join(" · ")
}

/// Whether "Entra" works now.
pub fn joinable(info: &EventInfo, now: i64) -> bool {
    info.online && now >= info.start_ms - JOIN_EARLY && now < info.end_ms
}

/// "10:00 – 11:00" (with the end day when it ends on another day).
pub fn time_span(info: &EventInfo) -> String {
    let (a, b) = (local(info.start_ms), local(info.end_ms));
    if a.date_naive() == b.date_naive() {
        format!("{} – {}", a.format("%H:%M"), b.format("%H:%M"))
    } else {
        format!(
            "{} – {} {}",
            a.format("%H:%M"),
            day_label(b.date_naive()),
            b.format("%H:%M")
        )
    }
}

/// "Oggi", "Domani", "gio 17 dic".
pub fn day_label(day: NaiveDate) -> String {
    let today = today();
    match (day - today).num_days() {
        0 => "Oggi".into(),
        1 => "Domani".into(),
        -1 => "Ieri".into(),
        _ => format!(
            "{} {} {}",
            WEEKDAYS[day.weekday().num_days_from_monday() as usize],
            day.day(),
            MONTHS_SHORT[day.month0() as usize]
        ),
    }
}

/// "giovedì 17 dicembre" (with the year when it is not this one).
pub fn long_date(day: NaiveDate) -> String {
    let base = format!(
        "{} {} {}",
        WEEKDAYS_LONG[day.weekday().num_days_from_monday() as usize],
        day.day(),
        MONTHS[day.month0() as usize]
    );
    if day.year() == today().year() {
        base
    } else {
        format!("{base} {}", day.year())
    }
}

/// For a chat bubble: "gio 17 dic · 10:00 – 11:00".
pub fn bubble_when(info: &EventInfo) -> String {
    format!(
        "{} · {}",
        day_label(local_date(info.start_ms)),
        time_span(info)
    )
}

/// "In corso · fino alle 16:00", "Tra 12 min · 15:00 – 16:00", "Domani · …".
fn next_when(info: &EventInfo, now: i64) -> String {
    if now >= info.start_ms {
        return format!(
            "In corso · fino alle {}",
            local(info.end_ms).format("%H:%M")
        );
    }
    let minutes = (info.start_ms - now + MINUTE - 1) / MINUTE;
    if minutes <= 60 {
        return format!("Tra {minutes} min · {}", time_span(info));
    }
    format!(
        "{} · {}",
        day_label(local_date(info.start_ms)),
        time_span(info)
    )
}

fn view_title(view: View, anchor: NaiveDate, first: NaiveDate) -> String {
    match view {
        View::Day => {
            let mut t = long_date(anchor);
            if anchor.year() == today().year() {
                t.push_str(&format!(" {}", anchor.year()));
            }
            capitalize(&t)
        }
        View::Month => capitalize(&format!(
            "{} {}",
            MONTHS[anchor.month0() as usize],
            anchor.year()
        )),
        View::Week => {
            let last = first + Duration::days(6);
            if first.month() == last.month() {
                format!(
                    "{} – {} {} {}",
                    first.day(),
                    last.day(),
                    MONTHS[last.month0() as usize],
                    last.year()
                )
            } else if first.year() == last.year() {
                format!(
                    "{} {} – {} {} {}",
                    first.day(),
                    MONTHS_SHORT[first.month0() as usize],
                    last.day(),
                    MONTHS_SHORT[last.month0() as usize],
                    last.year()
                )
            } else {
                format!(
                    "{} {} {} – {} {} {}",
                    first.day(),
                    MONTHS_SHORT[first.month0() as usize],
                    first.year(),
                    last.day(),
                    MONTHS_SHORT[last.month0() as usize],
                    last.year()
                )
            }
        }
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// "Hai già «Demo». Già impegnati con «Revisione»: Marco Bassi e Luca Moretti."
fn conflict_text(ctx: &Ctx, clashes: &[(String, String)]) -> String {
    let mut mine = None;
    let mut by_title: Vec<(String, Vec<String>)> = vec![];
    for (who, title) in clashes {
        if who == ctx.me {
            mine = Some(title.clone());
            continue;
        }
        match by_title.iter_mut().find(|(t, _)| t == title) {
            Some((_, names)) => names.push(ctx.name(who)),
            None => by_title.push((title.clone(), vec![ctx.name(who)])),
        }
    }
    let mut parts = vec![];
    if let Some(t) = mine {
        parts.push(format!("A quell'ora hai già «{t}»."));
    }
    for (title, names) in by_title {
        let who = match names.as_slice() {
            [one] => one.clone(),
            [rest @ .., last] => format!("{} e {last}", rest.join(", ")),
            [] => continue,
        };
        let verb = if names.len() == 1 { "È" } else { "Sono" };
        parts.push(format!("{verb} già in «{title}»: {who}."));
    }
    parts.join(" ")
}

/// The start time in a saved reminder line ("event:start").
fn reminder_start(line: &str) -> Option<i64> {
    line.rsplit_once(':')?.1.trim().parse().ok()
}

fn hours_of(t: NaiveTime) -> f32 {
    t.hour() as f32 + t.minute() as f32 / 60.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: &str, start_h: f64, end_h: f64) -> CalendarEvent {
        let day = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let base = day_start(day);
        CalendarEvent {
            chat_id: "c".into(),
            id: id.into(),
            creator: "a".into(),
            info: EventInfo {
                title: id.into(),
                start_ms: base + (start_h * HOUR as f64) as i64,
                end_ms: base + (end_h * HOUR as f64) as i64,
                notes: String::new(),
                online: true,
                reminder_min: 0,
            },
            cancelled: false,
            invited: vec!["a".into(), "b".into(), "me".into()],
            answers: vec![("a".into(), Rsvp::Yes)],
        }
    }

    #[test]
    fn overlapping_events_share_the_column() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        let (a, b, c, d) = (
            event("a", 9.0, 10.0),
            event("b", 9.5, 11.0),
            event("c", 10.0, 10.5),
            event("d", 14.0, 15.0),
        );
        let list = vec![&a, &b, &c, &d];
        assert_eq!(
            lanes(&list, day),
            vec![(0, 2, 1), (1, 2, 1), (0, 2, 1), (0, 1, 1)]
        );
        // A late event next to a long one stretches once the long one ends.
        let (e, f, g) = (
            event("e", 16.0, 17.0),
            event("f", 16.5, 17.5),
            event("g", 17.0, 18.0),
        );
        let list = vec![&e, &f, &g];
        assert_eq!(lanes(&list, day), vec![(0, 2, 1), (1, 2, 1), (0, 2, 1)]);
        let (h, i, j) = (
            event("h", 16.0, 17.0),
            event("i", 16.0, 16.5),
            event("j", 16.5, 17.0),
        );
        let list = vec![&h, &i, &j];
        // i and j share the second lane; h keeps the first.
        assert_eq!(lanes(&list, day), vec![(0, 2, 1), (1, 2, 1), (1, 2, 1)]);
    }

    #[test]
    fn weeks_months_and_slots() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(); // Thursday
        assert_eq!(monday_of(d), NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        assert_eq!(
            add_months(d, 1),
            NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()
        );
        assert_eq!(
            add_months(d, -12),
            NaiveDate::from_ymd_opt(2025, 12, 1).unwrap()
        );
        let days = plan_days(d);
        assert_eq!(days.len(), PLAN_DAYS);
        assert!(
            days.iter()
                .skip(1)
                .all(|d| d.weekday().num_days_from_monday() < 5)
        );
        assert_eq!(slot_of(9 * 60 + 40), Some(3));
        assert_eq!(slot_of(7 * 60), None);
        assert_eq!(slot_label(3), "09:30");
        assert_eq!(
            view_title(View::Week, d, monday_of(d)),
            "7 – 13 dicembre 2026"
        );
        let e = event("x", 10.0, 11.5);
        assert_eq!(counts(&e), "1 sì · 2 da rispondere");
        assert!(time_span(&e.info).ends_with("10:00 – 11:30"));
        assert!(joinable(&e.info, e.info.start_ms - 5 * MINUTE));
        assert!(!joinable(&e.info, e.info.start_ms - 30 * MINUTE));
    }

    #[test]
    fn saved_reminders_skip_old_ones() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("promemoria.txt");
        let soon = now_ms() + HOUR;
        let gone = now_ms() - 3 * DAY_MS;
        std::fs::write(&file, format!("a:{soon}\nb:{gone}\nrotto")).unwrap();
        let c = Calendar::new().remember_reminders(file.clone());
        assert!(c.reminded.contains(&format!("a:{soon}")));
        assert_eq!(c.reminded.len(), 1);
        c.save_reminders();
        assert_eq!(std::fs::read_to_string(file).unwrap(), format!("a:{soon}"));
    }
}

//! The Calls tab: the call history on the left, the person or group picked
//! on the right (see `ui/calls.slint`). A child of `chat`, whose window and
//! colleagues it reads.

use chrono::{Datelike, Local, NaiveDate};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use trillo_core::calendar::CalendarEvent;
use trillo_core::content::EventInfo;
use trillo_core::store::{CallOutcome, CallRecord, ChatSummary};
use trillo_protocol::api::ChatKind;

use super::{Ui, capitalized, hue, initials, local, presence_dot, presence_label};
use crate::calendar::{CALL_PREFIX, CallBlock};
use crate::{CallHist, CallRow, CallStat, Calls};

/// What the tab shows.
#[derive(Default)]
pub(super) struct CallHistory {
    pub records: Vec<CallRecord>,
    /// The person or group on the right ("": the colleagues, for a new call;
    /// `None`: not chosen yet, the latest call's).
    pub key: Option<String>,
    pub only_missed: bool,
}

/// Who a call was with, as the tab groups them.
#[derive(Clone)]
struct Who {
    key: String,
    chat: String,
    name: String,
    group: bool,
    /// The other person, in a call for two.
    user: Option<String>,
}

fn outcome_code(o: CallOutcome) -> i32 {
    match o {
        CallOutcome::Unknown => 0,
        CallOutcome::Answered => 1,
        CallOutcome::Missed => 2,
        CallOutcome::NoAnswer => 3,
    }
}

/// "42 min", "1 h 05 min", "40 s".
pub fn duration(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    let mins = secs / 60;
    match mins {
        0 if secs == 0 => "0 min".into(),
        0 => format!("{secs} s"),
        1..=59 => format!("{mins} min"),
        _ => format!("{} h {:02} min", mins / 60, mins % 60),
    }
}

fn day_title(day: NaiveDate) -> String {
    match (Local::now().date_naive() - day).num_days() {
        0 => "Oggi".into(),
        1 => "Ieri".into(),
        _ => capitalized(&crate::calendar::long_date(day)),
    }
}

/// "Oggi, 15:32", "Lun 14 dic, 09:12".
fn when(ms: i64) -> String {
    let t = local(ms);
    let day = match (Local::now().date_naive() - t.date_naive()).num_days() {
        0 => "Oggi".to_string(),
        1 => "Ieri".to_string(),
        _ => capitalized(&crate::calendar::day_label(t.date_naive())),
    };
    format!("{day}, {}", t.format("%H:%M"))
}

/// What a call says in a line: "Persa", "Nessuna risposta", "12 min".
pub fn short_line(c: &CallRecord, me: &str, group: bool) -> String {
    match c.outcome(me) {
        CallOutcome::Missed => "Persa".into(),
        CallOutcome::NoAnswer => "Nessuna risposta".into(),
        CallOutcome::Answered if group && c.people.len() > 2 => {
            format!("{} persone · {}", c.people.len(), duration(c.duration_ms()))
        }
        CallOutcome::Answered => duration(c.duration_ms()),
        CallOutcome::Unknown if c.sender == me => "In uscita".into(),
        CallOutcome::Unknown => "In arrivo".into(),
    }
}

impl Ui {
    fn call_who(&self, chat: &ChatSummary) -> Who {
        let group = chat.kind != ChatKind::Direct;
        let user = (!group)
            .then(|| chat.members.iter().find(|m| **m != self.me).cloned())
            .flatten();
        let name = user
            .as_ref()
            .and_then(|u| self.users.get(u))
            .map(|u| u.name.clone())
            .unwrap_or_else(|| chat.title.clone());
        Who {
            key: user.clone().unwrap_or_else(|| chat.id.clone()),
            chat: chat.id.clone(),
            name,
            group,
            user,
        }
    }

    fn who_of(&self, c: &CallRecord) -> Option<Who> {
        self.chats
            .iter()
            .find(|ch| ch.id == c.chat_id)
            .map(|ch| self.call_who(ch))
    }

    pub(super) fn set_calls(&mut self, records: Vec<CallRecord>) {
        self.calls.records = records;
        self.refresh_calls();
        self.refresh_calendar_calls();
    }

    /// The calls drawn among the events of the calendar.
    pub(super) fn refresh_calendar_calls(&mut self) {
        let me = self.me.clone();
        let blocks: Vec<CallBlock> = self
            .calls
            .records
            .iter()
            .filter_map(|c| {
                let who = self.who_of(c)?;
                let outcome = c.outcome(&me);
                let at = local(c.at).format("%H:%M");
                let label = match outcome {
                    CallOutcome::Missed => format!("{at} · persa"),
                    CallOutcome::NoAnswer => format!("{at} · nessuna risposta"),
                    CallOutcome::Answered => format!("{at} · {}", short_line(c, &me, who.group)),
                    CallOutcome::Unknown => at.to_string(),
                };
                let end = if c.until > c.at { c.until } else { c.at };
                Some(CallBlock {
                    event: CalendarEvent {
                        chat_id: c.chat_id.clone(),
                        id: format!("{CALL_PREFIX}{}", c.id),
                        creator: c.sender.clone(),
                        info: EventInfo {
                            title: who.name,
                            start_ms: c.at,
                            end_ms: end,
                            notes: String::new(),
                            online: c.video,
                            reminder_min: 0,
                        },
                        cancelled: false,
                        invited: vec![],
                        answers: vec![],
                    },
                    kind: if matches!(outcome, CallOutcome::Missed | CallOutcome::NoAnswer) {
                        2
                    } else {
                        1
                    },
                    label,
                })
            })
            .collect();
        self.with_cal(|cal, w, ctx| cal.set_calls(w, ctx, blocks));
    }

    /// A call clicked in the calendar: the Calls tab, on that person.
    pub(super) fn show_call(&mut self, chat: &str) {
        if let Some(who) = self
            .chats
            .iter()
            .find(|ch| ch.id == chat)
            .map(|ch| self.call_who(ch))
        {
            self.calls.only_missed = false;
            self.calls.key = Some(who.key);
            self.refresh_calls();
            self.window.set_section(1);
        }
    }

    pub(super) fn pick_call(&mut self, key: &str) {
        self.calls.key = Some(key.to_string());
        self.refresh_calls();
    }

    pub(super) fn filter_calls(&mut self, only_missed: bool) {
        self.calls.only_missed = only_missed;
        let me = self.me.clone();
        if only_missed
            && let Some(first) = self
                .calls
                .records
                .iter()
                .find(|c| c.outcome(&me) == CallOutcome::Missed)
                .and_then(|c| self.who_of(c))
        {
            self.calls.key = Some(first.key);
        }
        self.refresh_calls();
    }

    pub(super) fn refresh_calls(&mut self) {
        let me = self.me.clone();
        let g = self.window.global::<Calls>();
        let known: Vec<(&CallRecord, Who)> = self
            .calls
            .records
            .iter()
            .filter_map(|c| self.who_of(c).map(|w| (c, w)))
            .collect();
        if self.calls.key.is_none() {
            self.calls.key = Some(
                known
                    .first()
                    .map(|(_, w)| w.key.clone())
                    .unwrap_or_default(),
            );
        }
        let key = self.calls.key.clone().unwrap_or_default();

        // The list, by day.
        let week_ago = Local::now().timestamp_millis() - 7 * 24 * 3600 * 1000;
        let missed = known
            .iter()
            .filter(|(c, _)| c.at >= week_ago && c.outcome(&me) == CallOutcome::Missed)
            .count();
        let mut rows = vec![];
        let mut day = None;
        for (c, w) in &known {
            if self.calls.only_missed && c.outcome(&me) != CallOutcome::Missed {
                continue;
            }
            let d = local(c.at).date_naive();
            if day != Some(d) {
                day = Some(d);
                rows.push(CallRow {
                    header: day_title(d).into(),
                    ..Default::default()
                });
            }
            rows.push(CallRow {
                header: SharedString::default(),
                key: w.key.clone().into(),
                name: w.name.clone().into(),
                initials: initials(&w.name).into(),
                hue: hue(&w.key),
                photo: w.user.as_deref().map(|u| self.photo(u)).unwrap_or_default(),
                group: w.group,
                outcome: outcome_code(c.outcome(&me)),
                outgoing: c.sender == me,
                video: c.video,
                line: short_line(c, &me, w.group).into(),
                at: local(c.at).format("%H:%M").to_string().into(),
                selected: w.key == key,
            });
        }
        g.set_rows(ModelRc::new(VecModel::from(rows)));
        g.set_missed(missed as i32);
        g.set_only_missed(self.calls.only_missed);
        g.set_key(key.clone().into());
        if key.is_empty() {
            return;
        }

        // The person or group on the right.
        let mine: Vec<&CallRecord> = known
            .iter()
            .filter(|(_, w)| w.key == key)
            .map(|(c, _)| *c)
            .collect();
        let who = known
            .iter()
            .find(|(_, w)| w.key == key)
            .map(|(_, w)| w.clone())
            .or_else(|| {
                // Not in the history (any more): the direct chat, if any.
                self.chats
                    .iter()
                    .find(|ch| self.call_who(ch).key == key)
                    .map(|ch| self.call_who(ch))
            });
        let Some(who) = who else {
            self.calls.key = Some(String::new());
            g.set_key("".into());
            return;
        };
        g.set_chat(who.chat.clone().into());
        g.set_name(who.name.clone().into());
        g.set_initials(initials(&who.name).into());
        g.set_hue(hue(&who.key));
        g.set_group(who.group);
        g.set_photo(
            who.user
                .as_deref()
                .map(|u| self.photo(u))
                .unwrap_or_default(),
        );
        let user = who.user.as_ref().and_then(|u| self.users.get(u));
        g.set_presence(user.map_or(-1, |u| presence_dot(u.presence)));
        let last = mine.first().map(|c| {
            let t = local(c.at);
            let day = match (Local::now().date_naive() - t.date_naive()).num_days() {
                0 => "oggi".to_string(),
                1 => "ieri".to_string(),
                _ => crate::calendar::day_label(t.date_naive()),
            };
            format!("ultima chiamata {day} alle {}", t.format("%H:%M"))
        });
        let sub = match (user, who.group) {
            (Some(u), _) => {
                let state = if u.status.is_empty() {
                    capitalized(presence_label(u.presence))
                } else {
                    u.status.clone()
                };
                match last {
                    Some(l) => format!("{state} · {l}"),
                    None => state,
                }
            }
            (None, true) => {
                let n = self
                    .chats
                    .iter()
                    .find(|ch| ch.id == who.chat)
                    .map_or(0, |ch| ch.members.len());
                let base = format!("Gruppo di {n} persone");
                match last {
                    Some(l) => format!("{base} · {l}"),
                    None => base,
                }
            }
            (None, false) => last.map(|l| capitalized(&l)).unwrap_or_default(),
        };
        g.set_sub(sub.into());

        // This month.
        let now = Local::now();
        let month: Vec<&&CallRecord> = mine
            .iter()
            .filter(|c| {
                let t = local(c.at);
                t.year() == now.year() && t.month() == now.month()
            })
            .collect();
        let talked: i64 = month.iter().map(|c| c.duration_ms()).sum();
        let lost = month
            .iter()
            .filter(|c| c.outcome(&me) == CallOutcome::Missed)
            .count();
        let month_name = crate::calendar::MONTHS[now.month0() as usize];
        let stats = vec![
            CallStat {
                value: month.len().to_string().into(),
                label: format!(
                    "{} a {month_name}",
                    if month.len() == 1 {
                        "chiamata"
                    } else {
                        "chiamate"
                    }
                )
                .into(),
                alert: false,
            },
            CallStat {
                value: duration(talked).into(),
                label: "parlato in tutto".into(),
                alert: false,
            },
            CallStat {
                value: lost.to_string().into(),
                label: if lost == 1 {
                    "chiamata persa"
                } else {
                    "chiamate perse"
                }
                .into(),
                alert: lost > 0,
            },
        ];
        g.set_stats(ModelRc::new(VecModel::from(stats)));
        g.set_list_title(
            if who.group {
                "Le chiamate del gruppo".to_string()
            } else {
                format!("Tutte le chiamate con {}", super::first_name(&who.name))
            }
            .into(),
        );
        let longest = mine
            .iter()
            .map(|c| c.duration_ms())
            .max()
            .unwrap_or(0)
            .max(1);
        let history: Vec<CallHist> = mine
            .iter()
            .take(100)
            .map(|c| {
                let outcome = c.outcome(&me);
                let what = match outcome {
                    CallOutcome::Missed => "Persa",
                    CallOutcome::NoAnswer => "Nessuna risposta",
                    _ if c.sender == me => "In uscita",
                    _ => "In arrivo",
                };
                let ms = c.duration_ms();
                CallHist {
                    when: when(c.at).into(),
                    label: format!(
                        "{}{what} · {}",
                        if who.group { "Di gruppo · " } else { "" },
                        if c.video { "Video" } else { "Audio" }
                    )
                    .into(),
                    outcome: outcome_code(outcome),
                    outgoing: c.sender == me,
                    video: c.video,
                    share: if ms > 0 {
                        (ms as f32 / longest as f32).max(0.04)
                    } else {
                        0.0
                    },
                    duration: if ms > 0 { duration(ms) } else { "—".into() }.into(),
                }
            })
            .collect();
        g.set_history(ModelRc::new(VecModel::from(history)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_well() {
        assert_eq!(duration(40_000), "40 s");
        assert_eq!(duration(12 * 60_000 + 5_000), "12 min");
        assert_eq!(duration(65 * 60_000), "1 h 05 min");
    }
}

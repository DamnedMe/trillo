// The calendar: one week at a time, and under it what the chosen day and
// the day after hold.

import { useEffect, useState } from 'preact/hooks';

import type { CalendarEvent, CallRecord } from '../engine/protocol';
import { addDays, agendaDay, clock, monthLabel, startOfDay, weekdayShort, weekStart } from '../format';
import type { Session, State } from '../session';
import { Icon } from '../ui/icons';
import { Sheet } from '../ui/sheet';
import { EventDetails, EventForm, myAnswer } from './events';
import { callLine, callWho } from './calls';

type Over = { kind: 'event'; chat: string; id: string } | { kind: 'plan' };

const ANSWERED = { yes: 'Partecipi', maybe: 'Forse partecipi', no: 'Non partecipi' };

/** The events that touch the day starting at `day`, earliest first. */
function eventsOn(events: CalendarEvent[], day: number): CalendarEvent[] {
  const next = addDays(day, 1);
  return events
    .filter((event) => event.info.start_ms < next && event.info.end_ms > day)
    .sort((a, b) => a.info.start_ms - b.info.start_ms);
}

/** The calls started on the day starting at `day`, earliest first. */
function callsOn(calls: CallRecord[], day: number): CallRecord[] {
  const next = addDays(day, 1);
  return calls.filter((call) => call.at >= day && call.at < next).sort((a, b) => a.at - b.at);
}

export function Calendar({
  session,
  state,
  onCall,
}: {
  session: Session;
  state: State;
  /** A call tapped in the agenda: its history, in the Calls tab. */
  onCall: () => void;
}) {
  const [today] = useState(() => startOfDay(Date.now()));
  const [week, setWeek] = useState(() => weekStart(Date.now()));
  const [day, setDay] = useState(today);
  const [over, setOver] = useState<Over | null>(null);
  const [failed, setFailed] = useState(false);
  const me = state.account?.user_id;

  // One day more than the week: under Sunday the list shows Monday too.
  useEffect(() => {
    setFailed(false);
    session.showCalendar(week, addDays(week, 8)).catch(() => setFailed(true));
  }, [week, session]);

  // The calls of the history show among the events.
  useEffect(() => {
    if (state.calls === null) session.loadCalls().catch(() => {});
  }, [session, state.calls]);

  const events = state.calendar?.fromMs === week ? state.calendar.events : [];
  const calls = (state.calls ?? []).filter((call) => state.chats.some((chat) => chat.id === call.chat_id));
  const days = Array.from({ length: 7 }, (_, i) => addDays(week, i));
  const move = (weeks: number) => {
    const next = addDays(week, 7 * weeks);
    setWeek(next);
    // The same weekday of the other week, or today when it is that week.
    setDay(today >= next && today < addDays(next, 7) ? today : addDays(day, 7 * weeks));
  };
  const shown =
    over?.kind === 'event' ? events.find((event) => event.chat_id === over.chat && event.id === over.id) : undefined;
  const chats = state.chats.filter((chat) => chat.active);

  return (
    <>
      <section class="card week pop" aria-label="Settimana">
        <header class="panel-head">
          <h2>{monthLabel(day)}</h2>
          <button type="button" class="icon soft press" aria-label="Settimana precedente" onClick={() => move(-1)}>
            <Icon name="back" size={20} />
          </button>
          <button type="button" class="icon soft press" aria-label="Settimana successiva" onClick={() => move(1)}>
            <Icon name="next" size={20} />
          </button>
        </header>
        <div class="days">
          {days.map((start) => {
            const count = eventsOn(events, start).filter((event) => !event.cancelled).length;
            const dayCalls = callsOn(calls, start);
            const lost = dayCalls.some((call) => call.outcome === 'missed');
            const label = agendaDay(start, today);
            return (
              <button
                key={start}
                type="button"
                class={`day-button press${start === today ? ' today' : ''}`}
                aria-pressed={start === day}
                aria-label={`${label}, ${count === 0 ? 'niente in programma' : count === 1 ? '1 evento' : `${count} eventi`}${
                  dayCalls.length === 0 ? '' : dayCalls.length === 1 ? ', 1 chiamata' : `, ${dayCalls.length} chiamate`
                }${lost ? ', persa' : ''}`}
                onClick={() => setDay(start)}
              >
                <span>{weekdayShort(start)}</span>
                <b>{new Date(start).getDate()}</b>
                <i class={lost ? 'lost' : count > 0 ? 'has' : dayCalls.length > 0 ? 'calls' : ''} aria-hidden="true" />
              </button>
            );
          })}
        </div>
      </section>

      <section class="card panel pop" aria-label="Eventi">
        <div class="list agenda">
          {[day, addDays(day, 1)].map((start) => {
            const list = eventsOn(events, start);
            const dayCalls = callsOn(calls, start);
            const items = [
              ...list.map((event) => ({ at: event.info.start_ms, event, call: undefined })),
              ...dayCalls.map((call) => ({ at: call.at, event: undefined, call })),
            ].sort((a, b) => a.at - b.at);
            const said = [
              list.length === 0 ? 'Niente in programma' : list.length === 1 ? '1 evento' : `${list.length} eventi`,
              dayCalls.length === 0 ? '' : dayCalls.length === 1 ? '1 chiamata' : `${dayCalls.length} chiamate`,
            ]
              .filter(Boolean)
              .join(' · ');
            return (
              <div key={start} class="agenda-day">
                <div class="agenda-head">
                  <h2>{agendaDay(start, today)}</h2>
                  <span>{said}</span>
                </div>
                {items.map(({ event, call }) => {
                  if (call) {
                    const chat = state.chats.find((candidate) => candidate.id === call.chat_id)!;
                    const who = callWho(chat, state);
                    const lost = call.outcome === 'missed' || call.outcome === 'no_answer';
                    return (
                      <button
                        key={`call/${call.id}`}
                        type="button"
                        class={`agenda-row call press${lost ? ' failed' : ''}`}
                        onClick={onCall}
                      >
                        <span class="hours">
                          <b>{clock(call.at)}</b>
                          {call.outcome === 'answered' && call.until > call.at && <span>{clock(call.until)}</span>}
                        </span>
                        <span class="two-lines">
                          <b>
                            <Icon name={call.outcome === 'missed' ? 'missed' : call.video ? 'video' : 'call'} size={14} />
                            {who.name}
                          </b>
                          <span>{(call.video ? 'Videochiamata · ' : 'Chiamata · ') + callLine(call, me, who.group)}</span>
                        </span>
                      </button>
                    );
                  }
                  if (!event) return null;
                  const chat = state.chats.find((candidate) => candidate.id === event.chat_id);
                  const answer = myAnswer(event, me);
                  const done = event.info.end_ms < Date.now();
                  return (
                    <button
                      key={`${event.chat_id}/${event.id}`}
                      type="button"
                      class={`agenda-row press${event.cancelled ? ' off' : ''}`}
                      onClick={() => setOver({ kind: 'event', chat: event.chat_id, id: event.id })}
                    >
                      <span class="hours">
                        <b>{clock(event.info.start_ms)}</b>
                        <span>{clock(event.info.end_ms)}</span>
                      </span>
                      <span class="two-lines">
                        <b>{event.info.title}</b>
                        <span>
                          {[chat?.title, event.cancelled ? 'Annullata' : answer ? ANSWERED[answer] : 'Da confermare']
                            .filter(Boolean)
                            .join(' · ')}
                        </span>
                      </span>
                      {done && !event.cancelled && <span class="done">fatto</span>}
                    </button>
                  );
                })}
              </div>
            );
          })}
          {failed && (
            <p class="nothing" role="alert">
              Non riesco a leggere il calendario: chiudi e riapri Trillo.
            </p>
          )}
        </div>
        {chats.length > 0 && (
          <button type="button" class="wide soft press plan" onClick={() => setOver({ kind: 'plan' })}>
            <Icon name="plus" size={18} stroke={2.2} />
            Programma riunione
          </button>
        )}
      </section>

      {over && (
        <Sheet title={over.kind === 'plan' ? 'Programma riunione' : (shown?.info.title ?? 'Evento')} close={() => setOver(null)}>
          {over.kind === 'plan' && (
            <EventForm session={session} chats={chats} day={day} done={() => setOver(null)} />
          )}
          {over.kind === 'event' &&
            (shown ? (
              <EventDetails event={shown} session={session} state={state} close={() => setOver(null)} />
            ) : (
              <p class="nothing">Questo evento non c'è più.</p>
            ))}
        </Sheet>
      )}
    </>
  );
}

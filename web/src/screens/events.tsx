// Meetings and events: the card in a conversation, the form that plans
// one, and what the calendar shows about one.

import { useState } from 'preact/hooks';

import type { CalendarEvent, Chat, EventInfo, Rsvp } from '../engine/protocol';
import { dateField, timeField, whenLabel } from '../format';
import { type Session, type State, words } from '../session';
import { Avatar } from '../ui/avatar';
import { Icon } from '../ui/icons';

const ANSWERS: { answer: Rsvp; label: string }[] = [
  { answer: 'yes', label: 'Sì' },
  { answer: 'maybe', label: 'Forse' },
  { answer: 'no', label: 'No' },
];

/** The reminders the desktop app offers, in minutes before the start. */
const REMINDERS = [0, 5, 10, 15, 30];
const HALF_HOUR_MS = 30 * 60_000;

export function myAnswer(event: CalendarEvent, me: string | undefined): Rsvp | undefined {
  return event.answers.find((given) => given.user === me)?.answer;
}

/** "2 sì · 1 forse", or nothing while nobody has answered. */
export function answersLine(event: CalendarEvent): string {
  const count = (answer: Rsvp) => event.answers.filter((given) => given.answer === answer).length;
  return ANSWERS.map(({ answer, label }) => [count(answer), label.toLowerCase()] as const)
    .filter(([n]) => n > 0)
    .map(([n, label]) => `${n} ${label}`)
    .join(' · ');
}

/** "Partecipi?" with its three answers. */
export function RsvpChoice({
  event,
  session,
  me,
  fail,
}: {
  event: CalendarEvent;
  session: Session;
  me: string | undefined;
  fail: (text: string) => void;
}) {
  const [sending, setSending] = useState<Rsvp | null>(null);
  const mine = sending ?? myAnswer(event, me);
  const pick = async (answer: Rsvp) => {
    if (sending || answer === myAnswer(event, me)) return;
    setSending(answer);
    try {
      await session.answerEvent(event.chat_id, event.id, answer);
    } catch {
      fail('La risposta non è partita: controlla la connessione e riprova.');
    } finally {
      setSending(null);
    }
  };
  return (
    <div class="rsvp" role="radiogroup" aria-label="Partecipi?">
      {ANSWERS.map(({ answer, label }) => (
        <button
          key={answer}
          type="button"
          role="radio"
          class="press"
          aria-checked={mine === answer}
          onClick={() => void pick(answer)}
        >
          {label}
        </button>
      ))}
    </div>
  );
}

/** A meeting as a conversation shows it. */
export function EventCard({
  event,
  session,
  me,
  fail,
}: {
  event: CalendarEvent;
  session: Session;
  me: string | undefined;
  fail: (text: string) => void;
}) {
  const info = event.info;
  const over = info.end_ms < Date.now();
  const answers = answersLine(event);
  return (
    <div class={`event-card${event.cancelled ? ' off' : ''}`}>
      <div class="attachment">
        <span class="tile">
          <Icon name="calendar" size={18} />
        </span>
        <span class="two-lines">
          <b>{info.title}</b>
          <span>{whenLabel(info.start_ms, info.end_ms)}</span>
        </span>
      </div>
      {info.notes && <span class="text">{info.notes}</span>}
      {event.cancelled ? (
        <span class="elsewhere">Annullata</span>
      ) : (
        <>
          {info.online && <span class="elsewhere">Riunione in chiamata su Trillo</span>}
          {answers && <span class="elsewhere">{answers}</span>}
          {!over && <RsvpChoice event={event} session={session} me={me} fail={fail} />}
        </>
      )}
    </div>
  );
}

/** Everything about one event, for a sheet of the calendar. */
export function EventDetails({
  event,
  session,
  state,
  close,
}: {
  event: CalendarEvent;
  session: Session;
  state: State;
  close: () => void;
}) {
  const [failure, setFailure] = useState('');
  const [sure, setSure] = useState(false);
  const me = state.account?.user_id;
  const info = event.info;
  const chat = state.chats.find((candidate) => candidate.id === event.chat_id);
  const people = event.invited.map((id) => state.users.find((user) => user.id === id)).filter((user) => user !== undefined);
  const over = info.end_ms < Date.now();
  const answers = answersLine(event);

  const cancel = async () => {
    try {
      await session.cancelEvent(event.chat_id, event.id);
      close();
    } catch (error) {
      setFailure(`La riunione non è stata annullata: ${words(error)}`);
    }
  };

  return (
    <>
      <div class="sheet-head">
        {chat && <span class="over">{chat.title}</span>}
        <h2>{info.title}</h2>
        <p>{event.cancelled ? 'Annullata' : whenLabel(info.start_ms, info.end_ms)}</p>
      </div>
      {people.length > 0 && (
        <div class="invited">
          <span class="stack" aria-hidden="true">
            {people.slice(0, 5).map((user) => (
              <Avatar key={user.id} id={user.id} name={user.name} size="small" />
            ))}
          </span>
          <span>{answers || (people.length === 1 ? '1 invitato' : `${people.length} invitati`)}</span>
        </div>
      )}
      {info.notes && <p class="quote-box">{info.notes}</p>}
      {info.online && !event.cancelled && (
        <p class="hint">Si tiene in chiamata su Trillo. Dal telefono le chiamate arrivano con una delle prossime versioni: per ora entra dal computer.</p>
      )}
      {!event.cancelled && !over && (
        <div class="sheet-block">
          <span class="label">Partecipi?</span>
          <RsvpChoice event={event} session={session} me={me} fail={setFailure} />
        </div>
      )}
      {failure && (
        <p class="warning" role="alert">
          {failure}
        </p>
      )}
      <div class="sheet-actions">
        {event.creator === me &&
          !event.cancelled &&
          !over &&
          (sure ? (
            <button type="button" class="wide danger press" onClick={() => void cancel()}>
              Sì, annulla per tutti
            </button>
          ) : (
            <button type="button" class="wide quiet press" onClick={() => setSure(true)}>
              Annulla la riunione
            </button>
          ))}
        <button type="button" class="wide soft press" onClick={close}>
          Chiudi
        </button>
      </div>
    </>
  );
}

/** The form that plans a meeting; with `chats`, it also asks with whom. */
export function EventForm({
  session,
  chat,
  chats,
  day,
  done,
}: {
  session: Session;
  /** The conversation it is planned in, when it starts from one. */
  chat?: string;
  /** The conversations to choose from, when it starts from the calendar. */
  chats?: Chat[];
  /** The day to offer first. */
  day?: number;
  done: () => void;
}) {
  // The next half hour that has not started, on the day offered.
  const first = () => {
    const now = Date.now();
    const next = Math.ceil((now + 60_000) / HALF_HOUR_MS) * HALF_HOUR_MS;
    if (day === undefined || dateField(day) === dateField(now)) return next;
    const morning = new Date(day);
    morning.setHours(9, 0, 0, 0);
    return morning.getTime();
  };
  const [start] = useState(first);
  const [title, setTitle] = useState('');
  const [date, setDate] = useState(dateField(start));
  const [from, setFrom] = useState(timeField(start));
  const [to, setTo] = useState(timeField(start + HALF_HOUR_MS));
  const [online, setOnline] = useState(true);
  const [notes, setNotes] = useState('');
  const [reminder, setReminder] = useState(10);
  const [where, setWhere] = useState(chat ?? chats?.[0]?.id ?? '');
  const [failure, setFailure] = useState('');
  const [sending, setSending] = useState(false);

  const submit = async (e: Event) => {
    e.preventDefault();
    const startMs = new Date(`${date}T${from}`).getTime();
    let endMs = new Date(`${date}T${to}`).getTime();
    if (!title.trim() || Number.isNaN(startMs) || Number.isNaN(endMs)) {
      setFailure('Servono un titolo, il giorno e i due orari.');
      return;
    }
    // "Dalle 23:30 alle 00:30" ends the day after.
    if (endMs <= startMs) endMs += 24 * 60 * 60_000;
    if (!where) {
      setFailure('Scegli con chi è la riunione.');
      return;
    }
    const info: EventInfo = {
      title: title.trim(),
      start_ms: startMs,
      end_ms: endMs,
      notes: notes.trim() || undefined,
      online,
      reminder_min: reminder,
    };
    setSending(true);
    setFailure('');
    try {
      await session.planEvent(where, info);
      done();
    } catch (error) {
      setFailure(`La riunione non è stata creata: ${words(error)}`);
      setSending(false);
    }
  };

  return (
    <form class="sheet-form" onSubmit={submit}>
      <h2>Programma riunione</h2>
      <label class="field">
        <span>Titolo</span>
        <input value={title} onInput={(e) => setTitle(e.currentTarget.value)} maxLength={120} placeholder="Stand-up, demo, pranzo…" />
      </label>
      {chats && (
        <label class="field">
          <span>Con chi</span>
          <select value={where} onChange={(e) => setWhere(e.currentTarget.value)}>
            {chats.map((candidate) => (
              <option key={candidate.id} value={candidate.id}>
                {candidate.title}
              </option>
            ))}
          </select>
        </label>
      )}
      <label class="field">
        <span>Giorno</span>
        <input type="date" value={date} onInput={(e) => setDate(e.currentTarget.value)} />
      </label>
      <div class="pair">
        <label class="field">
          <span>Dalle</span>
          <input type="time" value={from} onInput={(e) => setFrom(e.currentTarget.value)} />
        </label>
        <label class="field">
          <span>Alle</span>
          <input type="time" value={to} onInput={(e) => setTo(e.currentTarget.value)} />
        </label>
      </div>
      <label class="field">
        <span>Note</span>
        <input value={notes} onInput={(e) => setNotes(e.currentTarget.value)} maxLength={500} placeholder="Facoltative" />
      </label>
      <label class="field">
        <span>Promemoria</span>
        <select value={String(reminder)} onChange={(e) => setReminder(Number(e.currentTarget.value))}>
          {REMINDERS.map((minutes) => (
            <option key={minutes} value={String(minutes)}>
              {minutes === 0 ? 'Nessuno' : `${minutes} minuti prima`}
            </option>
          ))}
        </select>
      </label>
      <label class="toggle">
        <input type="checkbox" checked={online} onChange={(e) => setOnline(e.currentTarget.checked)} />
        <span>In chiamata su Trillo</span>
      </label>
      {failure && (
        <p class="warning" role="alert">
          {failure}
        </p>
      )}
      <button type="submit" class="wide primary press" disabled={sending}>
        {sending ? 'Creo la riunione…' : 'Crea riunione'}
      </button>
    </form>
  );
}

// The call history: the people called lately on top, then every call by
// day (all, or the missed ones only). A call opens a sheet with that person
// or group: what to do, this month's numbers, every call with them.

import { useEffect, useState } from 'preact/hooks';

import type { CallRecord, Chat } from '../engine/protocol';
import { capital, clock, dayLabel, daysAgo, presenceLabel } from '../format';
import { words, type Session, type State } from '../session';
import { Avatar } from '../ui/avatar';
import { Icon } from '../ui/icons';
import { Choice, Sheet } from '../ui/sheet';
import type { Route } from '../app';
import { otherOf } from './home';

/** What is open over the list. */
type Over = { kind: 'pick' } | { kind: 'how'; chat: Chat } | { kind: 'who'; key: string };

/** Who a call was with: the person of a chat for two, or the group. */
export interface CallWho {
  key: string;
  chat: Chat;
  name: string;
  group: boolean;
  user?: string;
}

export function callWho(chat: Chat, state: State): CallWho {
  const other = otherOf(chat, state);
  return other
    ? { key: other.id, chat, name: other.name, group: false, user: other.id }
    : { key: chat.id, chat, name: chat.title, group: true };
}

/** "40 s", "12 min", "1 h 05 min". */
export function talkTime(ms: number): string {
  const secs = Math.floor(Math.max(0, ms) / 1000);
  const mins = Math.floor(secs / 60);
  if (mins === 0) return secs === 0 ? '0 min' : `${secs} s`;
  if (mins < 60) return `${mins} min`;
  return `${Math.floor(mins / 60)} h ${String(mins % 60).padStart(2, '0')} min`;
}

/** A call nobody has left after this long is taken as over (a device that crashed never tells). */
const STALE_MS = 4 * 3600 * 1000;
/** A call nobody has told about yet is going on for this long: the time to get in. */
const NEW_MS = 2 * 60 * 1000;

/**
 * Whether somebody is still in the call a message tells of, so it can be
 * joined. `call` is its record, when the history has it.
 */
export function callIsLive(call: CallRecord | undefined, at: number, now: number): boolean {
  if (!call) return now - at < NEW_MS;
  if (call.open_since > 0) return now - call.open_since < STALE_MS;
  return call.people.length === 0 && now - call.at < NEW_MS;
}

/** How a call that is over shows in its chat: "Chiamata vocale · 12 min", "Chiamata persa · Non hai risposto". */
export function callOver(
  call: CallRecord | undefined,
  video: boolean,
  group: boolean,
): { title: string; sub: string; missed: boolean } {
  const missed = call?.outcome === 'missed';
  const title = missed ? (video ? 'Videochiamata persa' : 'Chiamata persa') : video ? 'Videochiamata' : 'Chiamata vocale';
  let sub = 'Terminata';
  if (call?.outcome === 'missed') sub = group ? 'Non c’eri' : 'Non hai risposto';
  else if (call?.outcome === 'no_answer') sub = 'Nessuna risposta';
  else if (call?.outcome === 'answered')
    sub = group && call.people.length > 2 ? `${talkTime(call.duration_ms)} · ${call.people.length} persone` : talkTime(call.duration_ms);
  return { title, sub, missed };
}

/** What a call says in one line: "Persa", "Nessuna risposta", "12 min". */
export function callLine(call: CallRecord, me: string | undefined, group: boolean): string {
  switch (call.outcome) {
    case 'missed':
      return 'Persa';
    case 'no_answer':
      return 'Nessuna risposta';
    case 'answered':
      return (group && call.people.length > 2 ? `${call.people.length} persone · ` : '') + talkTime(call.duration_ms);
    default:
      return call.sender === me ? 'In uscita' : 'In arrivo';
  }
}

const failed = (call: CallRecord) => call.outcome === 'missed' || call.outcome === 'no_answer';

function Way({ call, me }: { call: CallRecord; me?: string }) {
  return (
    <Icon
      name={call.outcome === 'missed' ? 'missed' : call.sender === me ? 'outgoing' : 'incoming'}
      size={13}
      stroke={2.6}
    />
  );
}

export function CallList({ session, state, go }: { session: Session; state: State; go: (route: Route) => void }) {
  const [over, setOver] = useState<Over | null>(null);
  const [onlyMissed, setOnlyMissed] = useState(false);
  const [failure, setFailure] = useState('');
  useEffect(() => {
    session.loadCalls().catch(() => setFailure('Non riesco a leggere le chiamate: riprova tra un momento.'));
  }, [session]);

  const me = state.account?.user_id;
  const callable = state.chats.filter((chat) => chat.active);
  const start = (chat: Chat, video: boolean) => {
    setOver(null);
    setFailure('');
    session.enterCall(chat.id, video, true).catch((error) => setFailure(words(error)));
  };
  const calls = (state.calls ?? []).flatMap((call) => {
    const chat = state.chats.find((candidate) => candidate.id === call.chat_id);
    return chat ? [{ call, who: callWho(chat, state) }] : [];
  });
  const missedOf = (key: string) =>
    calls.filter(({ call, who }) => who.key === key && call.outcome === 'missed' && daysAgo(call.at) < 7).length;
  const missed = calls.filter(({ call }) => call.outcome === 'missed' && daysAgo(call.at) < 7).length;

  // The people (and groups) called lately, most recent first.
  const recent: CallWho[] = [];
  for (const { who } of calls) {
    if (recent.length >= 8) break;
    if (!recent.some((r) => r.key === who.key)) recent.push(who);
  }

  // The list, by day.
  const days: { label: string; rows: typeof calls }[] = [];
  for (const row of calls) {
    if (onlyMissed && row.call.outcome !== 'missed') continue;
    const label = dayLabel(row.call.at);
    const last = days[days.length - 1];
    if (last?.label === label) last.rows.push(row);
    else days.push({ label, rows: [row] });
  }

  const shown = over?.kind === 'who' ? (calls.find(({ who }) => who.key === over.key)?.who ?? null) : null;

  return (
    <section class="card panel pop call-history" aria-label="Chiamate">
      <header class="panel-head">
        <h2>Chiamate</h2>
        <span class="count" />
        <button
          type="button"
          class="icon soft press"
          aria-label="Nuova chiamata"
          disabled={callable.length === 0}
          onClick={() => setOver({ kind: 'pick' })}
        >
          <Icon name="plus" size={20} />
        </button>
      </header>
      {recent.length > 0 && (
        <div class="recent-people" role="group" aria-label="Persone recenti">
          {recent.map((who) => {
            const n = missedOf(who.key);
            const user = who.user ? state.users.find((u) => u.id === who.user) : undefined;
            return (
              <button
                key={who.key}
                type="button"
                class="recent press"
                aria-label={n > 0 ? `${who.name}, ${n === 1 ? '1 chiamata persa' : `${n} chiamate perse`}` : who.name}
                onClick={() => setOver({ kind: 'who', key: who.key })}
              >
                <span class="recent-face">
                  <Avatar id={who.key} name={who.name} size="row" presence={user?.presence} />
                  {n > 0 && <b class="recent-missed">{n}</b>}
                </span>
                <span class="recent-name">{who.name.split(/\s+/u)[0]}</span>
              </button>
            );
          })}
        </div>
      )}
      <div class="segmented calls-filter" role="radiogroup" aria-label="Quali chiamate" data-at={onlyMissed ? 1 : 0}>
        <span class="thumb" aria-hidden="true" />
        <button type="button" role="radio" aria-checked={!onlyMissed} onClick={() => setOnlyMissed(false)}>
          Tutte
        </button>
        <button type="button" role="radio" aria-checked={onlyMissed} onClick={() => setOnlyMissed(true)}>
          Perse
          {missed > 0 && <b class="missed-count">{missed}</b>}
        </button>
      </div>
      <div class="list fade">
        {days.map((day) => (
          <div key={day.label} class="call-day">
            <h3 class="call-day-head">{day.label}</h3>
            {day.rows.map(({ call, who }) => {
              const user = who.user ? state.users.find((u) => u.id === who.user) : undefined;
              return (
                <button
                  key={call.id}
                  type="button"
                  class={`chat-row call-row press${failed(call) ? ' failed' : ''}${call.outcome === 'missed' ? ' missed' : ''}`}
                  onClick={() => setOver({ kind: 'who', key: who.key })}
                >
                  <Avatar id={who.key} name={who.name} size="row" presence={user?.presence} />
                  <span class="chat-row-text">
                    <span class="chat-row-top">
                      <b>{who.name}</b>
                      <time>{clock(call.at)}</time>
                    </span>
                    <span class="chat-row-bottom">
                      <span class="preview call-way">
                        <Way call={call} me={me} />
                        {callLine(call, me, who.group)}
                        {call.video && <Icon name="video" size={13} />}
                      </span>
                    </span>
                  </span>
                </button>
              );
            })}
          </div>
        ))}
        {state.calls !== null && days.length === 0 && !failure && (
          <p class="nothing">
            {onlyMissed ? 'Nessuna chiamata persa.' : 'Ancora nessuna chiamata. Tocca il più qui sopra per chiamare qualcuno.'}
          </p>
        )}
        {failure && (
          <p class="nothing" role="alert">
            {failure}
          </p>
        )}
      </div>

      {over?.kind === 'pick' && (
        <Sheet title="Chi vuoi chiamare" close={() => setOver(null)}>
          <div class="sheet-head">
            <h2>Chi vuoi chiamare?</h2>
          </div>
          <div class="sheet-list">
            {callable.map((chat) => {
              const other = otherOf(chat, state);
              return (
                <button key={chat.id} type="button" class="chat-row press" onClick={() => setOver({ kind: 'how', chat })}>
                  <Avatar id={other?.id ?? chat.id} name={chat.title} size="row" presence={other?.presence} />
                  <span class="chat-row-text">
                    <span class="chat-row-top">
                      <b>{chat.title}</b>
                    </span>
                  </span>
                </button>
              );
            })}
          </div>
        </Sheet>
      )}
      {over?.kind === 'how' && (
        <Sheet title={`Chiama ${over.chat.title}`} close={() => setOver(null)}>
          <div class="sheet-head">
            <h2>{over.chat.title}</h2>
          </div>
          <div class="choices">
            <Choice icon={<Icon name="call" size={20} />} label="Chiamata" onClick={() => start(over.chat, false)} />
            <Choice icon={<Icon name="video" size={20} />} label="Videochiamata" onClick={() => start(over.chat, true)} />
          </div>
        </Sheet>
      )}
      {shown && (
        <Sheet title={shown.name} close={() => setOver(null)}>
          <CallPerson
            who={shown}
            calls={calls.filter(({ who }) => who.key === shown.key).map(({ call }) => call)}
            session={session}
            state={state}
            call={(video) => start(shown.chat, video)}
            chat={() => {
              setOver(null);
              go({ name: 'chat', id: shown.chat.id });
            }}
          />
        </Sheet>
      )}
    </section>
  );
}

function CallPerson({
  who,
  calls,
  session,
  state,
  call,
  chat,
}: {
  who: CallWho;
  calls: CallRecord[];
  session: Session;
  state: State;
  call: (video: boolean) => void;
  chat: () => void;
}) {
  const [note, setNote] = useState('');
  const me = state.account?.user_id;
  const user = who.user ? state.users.find((u) => u.id === who.user) : undefined;
  const last = calls[0];
  const lastLine = last ? `ultima chiamata ${dayLabel(last.at).toLowerCase()} alle ${clock(last.at)}` : '';
  const sub = user
    ? [user.status || capital(presenceLabel(user.presence)), lastLine].filter(Boolean).join(' · ')
    : [`Gruppo di ${who.chat.members.length} persone`, lastLine].filter(Boolean).join(' · ');
  const now = new Date();
  const month = calls.filter((c) => {
    const d = new Date(c.at);
    return d.getMonth() === now.getMonth() && d.getFullYear() === now.getFullYear();
  });
  const monthName = now.toLocaleDateString('it-IT', { month: 'long' });
  const lost = month.filter((c) => c.outcome === 'missed').length;
  const stats = [
    { value: String(month.length), label: `${month.length === 1 ? 'chiamata' : 'chiamate'} a ${monthName}`, alert: false },
    { value: talkTime(month.reduce((sum, c) => sum + c.duration_ms, 0)), label: 'parlato in tutto', alert: false },
    { value: String(lost), label: lost === 1 ? 'chiamata persa' : 'chiamate perse', alert: lost > 0 },
  ];
  const trillo = () => {
    setNote('');
    session
      .trilloTo(who.chat.id)
      .then(() => setNote('Trillo mandato.'))
      .catch((error) => setNote(words(error)));
  };

  return (
    <div class="call-person">
      <div class="call-person-head">
        <Avatar id={who.key} name={who.name} size="big" presence={user?.presence} />
        <span class="two-lines">
          <b>{who.name}</b>
          <span>{sub}</span>
        </span>
      </div>
      <div class={`call-actions${who.group ? ' three' : ''}`}>
        <button type="button" class="press main" onClick={() => call(false)}>
          <Icon name="call" size={19} />
          Chiama
        </button>
        <button type="button" class="press" onClick={() => call(true)}>
          <Icon name="video" size={20} />
          Video
        </button>
        <button type="button" class="press" onClick={chat}>
          <Icon name="chat" size={19} />
          Chat
        </button>
        {!who.group && (
          <button type="button" class="press nudge" onClick={trillo}>
            <Icon name="bell" size={19} />
            Trillo
          </button>
        )}
      </div>
      {note && (
        <p class="hint" role="status">
          {note}
        </p>
      )}
      <div class="call-stats">
        {stats.map((s) => (
          <div key={s.label} class={s.alert ? 'alert' : ''}>
            <b>{s.value}</b>
            <span>{s.label}</span>
          </div>
        ))}
      </div>
      <div class="call-past">
        <b>{who.group ? 'Le chiamate del gruppo' : `Tutte le chiamate con ${who.name.split(/\s+/u)[0]}`}</b>
        {calls.slice(0, 60).map((c) => {
          const what = c.outcome === 'missed' ? 'Persa' : c.outcome === 'no_answer' ? 'Nessuna risposta' : c.sender === me ? 'In uscita' : 'In arrivo';
          return (
            <div key={c.id} class={`call-past-row${failed(c) ? ' failed' : ''}`}>
              <span class="call-chip" aria-hidden="true">
                <Way call={c} me={me} />
              </span>
              <span class="two-lines">
                <span>
                  {who.group ? 'Di gruppo · ' : ''}
                  {what} · {c.video ? 'Video' : 'Audio'}
                </span>
                <span class="when">
                  {dayLabel(c.at)}, {clock(c.at)}
                </span>
              </span>
              <span class="call-length">{c.duration_ms > 0 ? talkTime(c.duration_ms) : '—'}</span>
            </div>
          );
        })}
      </div>
    </div>
  );
}

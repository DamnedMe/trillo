// One conversation: the messages slide under two glass bars, the name at
// the top and the message field at the bottom.

import { useEffect, useMemo, useRef, useState } from 'preact/hooks';

import type { Chat, Message } from '../engine/protocol';
import { clock, dayLabel, daysAgo, isOnline, presenceLabel } from '../format';
import type { Outgoing, Session, State } from '../session';
import { Avatar } from '../ui/avatar';
import { useRing } from '../ui/hooks';
import { Icon, Ticks } from '../ui/icons';
import { otherOf } from './home';

/** Messages of one person this close together read as one turn. */
const SAME_TURN_MS = 5 * 60_000;
/** A trillo is a tap on the shoulder, not a drum roll. */
const TRILLO_REST_MS = 5_000;

type Item =
  | { kind: 'day'; key: string; label: string }
  | { kind: 'line'; key: string; text: string }
  | { kind: 'trillo'; key: string; text: string }
  | { kind: 'bubble'; key: string; message: Message; mine: boolean; first: boolean; last: boolean };

function firstName(name: string): string {
  return name.split(/\s+/u)[0] ?? name;
}

/** The messages as the rows to draw: days, turns, lines of the system. */
function rows(messages: Message[], state: State, group: boolean): Item[] {
  const me = state.account?.user_id;
  const name = (id: string) => state.users.find((user) => user.id === id)?.name ?? 'Qualcuno';
  const items: Item[] = [];
  // The message before, while it belongs to the turn that may go on.
  let previous: Message | undefined;
  let day: number | undefined;
  for (const message of messages) {
    const key = message.content.id;
    if (day !== daysAgo(message.at)) {
      day = daysAgo(message.at);
      items.push({ kind: 'day', key: `day-${key}`, label: dayLabel(message.at) });
      previous = undefined;
    }
    const mine = message.sender === me;
    if (message.sender === '' || message.content.type === 'chat_meta') {
      items.push({ kind: 'line', key, text: message.sender === '' ? (message.content.text ?? '') : message.preview });
      previous = undefined;
      continue;
    }
    if (message.content.type === 'trillo') {
      const text = mine
        ? 'Hai mandato un trillo'
        : `${firstName(name(message.sender))} ${group ? 'ha' : 'ti ha'} mandato un trillo`;
      items.push({ kind: 'trillo', key, text: `${text} · ${clock(message.at)}` });
      previous = undefined;
      continue;
    }
    const sameTurn =
      previous !== undefined && previous.sender === message.sender && message.at - previous.at < SAME_TURN_MS;
    const before = items[items.length - 1];
    if (sameTurn && before?.kind === 'bubble') before.last = false;
    items.push({ kind: 'bubble', key, message, mine, first: !sameTurn, last: true });
    previous = message;
  }
  return items;
}

function subtitle(chat: Chat, state: State): string {
  const other = otherOf(chat, state);
  if (chat.kind === 'direct') {
    if (!other) return '';
    return other.status ? `${presenceLabel(other.presence)} · ${other.status}` : presenceLabel(other.presence);
  }
  const me = state.account?.user_id;
  const online = state.users.filter(
    (user) => user.id !== me && chat.members.includes(user.id) && isOnline(user.presence),
  ).length;
  const members = chat.members.length === 1 ? '1 membro' : `${chat.members.length} membri`;
  return online > 0 ? `${members} · ${online} online` : members;
}

export function Conversation({
  session,
  state,
  chatId,
  back,
}: {
  session: Session;
  state: State;
  chatId: string;
  back: () => void;
}) {
  const chat = state.chats.find((candidate) => candidate.id === chatId);
  const open = state.open?.id === chatId ? state.open : null;
  const group = chat !== undefined && chat.kind !== 'direct';
  const other = chat && otherOf(chat, state);
  const others = chat ? Math.max(chat.members.length - 1, 1) : 1;

  const [draft, setDraft] = useState('');
  const [resting, setResting] = useState(false);
  const [shook, setShook] = useState(false);
  const [failure, setFailure] = useState('');
  const scroller = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const shaking = useRing(state.ring) === chatId || shook;

  const items = useMemo(() => rows(open?.messages ?? [], state, group), [open?.messages, state, group]);

  // The list is laid out from the bottom: zero is the latest message.
  const toLatest = () => scroller.current?.scrollTo({ top: 0 });

  const send = (e: Event) => {
    e.preventDefault();
    const text = draft.trim();
    if (!text) return;
    setDraft('');
    void session.send(text);
    toLatest();
  };

  const trillo = async () => {
    if (resting) return;
    setResting(true);
    setShook(true);
    setFailure('');
    setTimeout(() => setShook(false), 600);
    setTimeout(() => setResting(false), TRILLO_REST_MS);
    try {
      await session.trillo();
      toLatest();
    } catch {
      setFailure('Il trillo non è partito: controlla la connessione e riprova.');
    }
  };

  // Near the oldest message shown, the page before it is read.
  const loading = useRef(false);
  const onScroll = () => {
    const el = scroller.current;
    if (!el || !open?.more || loading.current) return;
    if (el.scrollHeight - el.clientHeight + el.scrollTop > 120) return;
    loading.current = true;
    void session.older().finally(() => {
      loading.current = false;
    });
  };
  useEffect(() => {
    setFailure('');
  }, [chatId]);

  const short = chat ? (group ? chat.title : firstName(chat.title)) : '';
  const canWrite = chat?.active !== false;

  return (
    <main class="app conversation pop">
      <div class={`messages${shaking ? ' shake' : ''}`} ref={scroller} onScroll={onScroll}>
        <div class="thread">
          {open?.more && (
            <button type="button" class="older press" onClick={() => void session.older()}>
              Messaggi precedenti
            </button>
          )}
          {open && open.messages.length === 0 && open.outgoing.length === 0 && (
            <p class="day">Nessun messaggio, per ora. Scrivi tu il primo.</p>
          )}
          {items.map((item) => {
            switch (item.kind) {
              case 'day':
                return (
                  <div key={item.key} class="day">
                    {item.label}
                  </div>
                );
              case 'line':
                return (
                  <p key={item.key} class="line">
                    {item.text}
                  </p>
                );
              case 'trillo':
                return (
                  <div key={item.key} class="nudge msg">
                    <Icon name="bell" size={14} stroke={2.2} />
                    <span>{item.text}</span>
                  </div>
                );
              case 'bubble':
                return (
                  <Bubble
                    key={item.key}
                    item={item}
                    group={group}
                    others={others}
                    sender={state.users.find((user) => user.id === item.message.sender)?.name ?? 'Qualcuno'}
                  />
                );
            }
          })}
          {open?.outgoing.map((out) => (
            <Pending key={out.key} out={out} retry={() => void session.retry(out.key)} />
          ))}
          {failure && (
            <p class="line" role="alert">
              {failure}
            </p>
          )}
        </div>
      </div>

      <header class="glass bar">
        <button type="button" class="icon press" aria-label="Torna alle chat" onClick={back}>
          <Icon name="back" />
        </button>
        {chat && <Avatar id={other?.id ?? chat.id} name={chat.title} size="bar" presence={other?.presence} />}
        <div class="bar-text">
          <h1>{chat?.title ?? 'Chat'}</h1>
          {chat && <p>{subtitle(chat, state)}</p>}
        </div>
        {chat && canWrite && (
          <button
            type="button"
            class="icon nudge-button press"
            aria-label="Manda un trillo"
            disabled={resting}
            onClick={() => void trillo()}
          >
            <Icon name="bell" size={19} stroke={2.2} />
          </button>
        )}
      </header>

      {canWrite ? (
        <form class="glass composer" onSubmit={send}>
          <label class="sr" for="messaggio">
            Messaggio per {chat?.title ?? 'questa chat'}
          </label>
          <input
            id="messaggio"
            ref={field}
            value={draft}
            onInput={(e) => setDraft(e.currentTarget.value)}
            placeholder={short ? `Scrivi a ${short}…` : 'Scrivi un messaggio…'}
            autocomplete="off"
            enterkeyhint="send"
            maxLength={4000}
          />
          {draft.trim() && (
            <button
              type="submit"
              class="icon primary press pop"
              aria-label="Invia"
              // The tap must not take the keyboard away.
              onPointerDown={(e) => e.preventDefault()}
            >
              <Icon name="send" size={18} stroke={2.2} />
            </button>
          )}
        </form>
      ) : (
        <p class="glass composer closed">Non fai più parte di questa chat.</p>
      )}
    </main>
  );
}

function Bubble({
  item,
  group,
  others,
  sender,
}: {
  item: Extract<Item, { kind: 'bubble' }>;
  group: boolean;
  /** How many people could read a message of mine. */
  others: number;
  sender: string;
}) {
  const { message, mine, first, last } = item;
  const content = message.content;
  const text = content.type === 'text';
  const forwarded = typeof content.forwarded_from === 'string' ? content.forwarded_from : '';
  const read = message.read_by > 0;
  const readByAll = group ? message.read_by >= others : read;

  return (
    <div class={`turn msg${mine ? ' mine' : ''}${last ? ' last' : ''}`}>
      {group && !mine && (last ? <Avatar id={message.sender} name={sender} size="tiny" /> : <span class="avatar-gap" />)}
      <div class="turn-body">
        {group && !mine && first && <span class="author">{sender}</span>}
        <div class="bubble">
          {message.deleted ? (
            <i class="gone">Messaggio eliminato</i>
          ) : (
            <>
              {forwarded && (
                <span class="forwarded">
                  <Icon name="forward" size={13} stroke={2.2} />
                  Inoltrato da {forwarded}
                </span>
              )}
              <span class="text">{text ? content.text : message.preview}</span>
              {!text && <span class="elsewhere">Per ora si apre dal computer</span>}
            </>
          )}
        </div>
        {last && (
          <span class="meta">
            {mine && group && read && <span>Letto da {message.read_by}</span>}
            {mine && (
              <span class={`ticks${readByAll ? ' all' : ''}`}>
                <Ticks read={read} />
                <span class="sr">{read ? 'Letto' : 'Inviato'}</span>
              </span>
            )}
            {message.edited && !message.deleted && <span>modificato</span>}
            <time>{clock(message.at)}</time>
          </span>
        )}
      </div>
    </div>
  );
}

function Pending({ out, retry }: { out: Outgoing; retry: () => void }) {
  return (
    <div class={`turn mine last msg${out.failed ? ' failed' : ' sending'}`}>
      <div class="turn-body">
        <div class="bubble">
          <span class="text">{out.text}</span>
        </div>
        <span class="meta">
          {out.failed ? (
            <button type="button" class="again press" onClick={retry}>
              <Icon name="retry" size={13} stroke={2.2} />
              Non inviato: riprova
            </button>
          ) : (
            <span>Invio…</span>
          )}
        </span>
      </div>
    </div>
  );
}

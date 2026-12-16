// The home: one widget at a time, the list of chats, and at the bottom
// the row with Trillo's mark, the three sections and my own avatar.

import { useLayoutEffect, useMemo, useRef, useState } from 'preact/hooks';

import type { Route } from '../app';
import type { Chat, User } from '../engine/protocol';
import { isOnline, presenceLabel, shortTime, startsIn } from '../format';
import { install, installLater, useInstall } from '../install';
import type { Session, State } from '../session';
import { Avatar } from '../ui/avatar';
import { useLongPress, useRing } from '../ui/hooks';
import { Icon, Logo } from '../ui/icons';
import { Choice, Sheet } from '../ui/sheet';
import { Calendar } from './calendar';
import { CallList } from './calls';
import { PushAsk } from './notify';
import { archivedRow, homeWidgets, setHomeWidgets, WIDGETS, type WidgetId } from '../prefs';

export type Tab = 'chat' | 'calls' | 'calendar';

/** Where ten taps in a row on the mark lead. */
const SURPRISE = 'https://youtu.be/dQw4w9WgXcQ';

/** Trillo's mark in the dock: a tap makes it jump and ring once, like a
 *  trillo; ten in a row, each within a second and a half of the one
 *  before, are a surprise. */
function LogoButton() {
  // Each tap gets a new key, so the animation starts over even mid-way.
  const [ring, setRing] = useState(0);
  const taps = useRef({ count: 0, at: 0 });
  return (
    <button
      type="button"
      class="glass round press logo-button"
      aria-label="Trillo"
      onClick={() => {
        setRing((n) => n + 1);
        if (navigator.userActivation?.hasBeenActive) navigator.vibrate?.(15);
        const now = Date.now();
        const t = taps.current;
        t.count = now - t.at < 1500 ? t.count + 1 : 1;
        t.at = now;
        if (t.count >= 10) {
          t.count = 0;
          window.open(SURPRISE, '_blank', 'noopener');
        }
      }}
    >
      <span key={ring} class={ring > 0 ? 'logo-ring' : undefined}>
        <Logo size={32} />
      </span>
    </button>
  );
}
const TABS: Tab[] = ['chat', 'calls', 'calendar'];

interface Props {
  session: Session;
  state: State;
  tab: Tab;
  onTab: (tab: Tab) => void;
  go: (route: Route) => void;
}

/** The colleague a chat between two is with. */
export function otherOf(chat: Chat, state: State): User | undefined {
  if (chat.kind !== 'direct') return undefined;
  const me = state.account?.user_id;
  const id = chat.members.find((member) => member !== me);
  return state.users.find((user) => user.id === id);
}

export function Home({ session, state, tab, onTab, go }: Props) {
  const me = session.me;
  const unread = state.chats.reduce((sum, chat) => sum + (chat.muted ? 0 : chat.unread), 0);
  const trilli = state.chats.filter((chat) => chat.trillo).length;

  return (
    <main class="app home">
      {tab === 'chat' && <Widgets session={session} state={state} onTab={onTab} />}
      {tab === 'chat' && <ChatList session={session} state={state} go={go} unread={unread} trilli={trilli} />}
      {tab === 'calls' && <CallList session={session} state={state} go={go} />}
      {tab === 'calendar' && <Calendar session={session} state={state} onCall={() => onTab('calls')} />}

      <div class="dock">
        <LogoButton />
        <nav class="glass tabs" role="tablist" aria-label="Sezioni" data-at={TABS.indexOf(tab)}>
          <span class="thumb" aria-hidden="true" />
          <button
            type="button"
            role="tab"
            class="press"
            aria-selected={tab === 'chat'}
            aria-label={
              trilli > 0 ? 'Chat, un trillo ti aspetta' : unread > 0 ? `Chat, ${unread} non letti` : 'Chat'
            }
            title="Chat"
            onClick={() => onTab('chat')}
          >
            <Icon name="chat" />
            {trilli > 0 ? (
              <span class="badge badge-trillo" aria-hidden="true">
                <span class="bell">
                  <Icon name="bell" size={11} stroke={2.6} />
                </span>
              </span>
            ) : (
              unread > 0 && (
                <span class="badge" aria-hidden="true">
                  {unread > 99 ? '99+' : unread}
                </span>
              )
            )}
          </button>
          <button
            type="button"
            role="tab"
            class="press"
            aria-selected={tab === 'calls'}
            aria-label="Chiamate"
            title="Chiamate"
            onClick={() => onTab('calls')}
          >
            <Icon name="call" size={21} />
          </button>
          <button
            type="button"
            role="tab"
            class="press"
            aria-selected={tab === 'calendar'}
            aria-label="Calendario"
            title="Calendario"
            onClick={() => onTab('calendar')}
          >
            <Icon name="calendar" />
          </button>
        </nav>
        <button
          type="button"
          class="glass round press"
          aria-label={`Il tuo stato: ${me ? presenceLabel(me.presence) : 'sconosciuto'}. Apri profilo e impostazioni`}
          onClick={() => go({ name: 'settings' })}
        >
          <Avatar id={me?.id ?? ''} name={me?.name ?? ''} size="bar" presence={me?.presence} />
        </button>
      </div>
    </main>
  );
}

// ---- widgets --------------------------------------------------------------

/** Set when the person said "later" to notifications: the home stops asking. */
const PUSH_LATER = 'trillo-notifiche-dopo';

function saidLater(): boolean {
  try {
    return localStorage.getItem(PUSH_LATER) === '1';
  } catch {
    return false;
  }
}

function Widgets({ session, state, onTab }: { session: Session; state: State; onTab: (tab: Tab) => void }) {
  const [at, setAt] = useState(0);
  const strip = useRef<HTMLDivElement>(null);
  const [later, setLater] = useState(saidLater);
  const [asking, setAsking] = useState(false);
  const me = state.account?.user_id;
  const others = state.users.filter((user) => user.id !== me);
  const online = others.filter((user) => isOnline(user.presence));
  const event = state.nextEvent;
  // Until notifications are on (or the person says "later"), the first
  // widget is the way to them.
  const ask = !later && (state.push === 'off' || state.push === 'needs-home');
  // One question at a time: once notifications are settled, a phone that
  // can install Trillo as an app (Android) says so in the same place.
  const app = useInstall();
  const offer = !ask && app.can && !app.later;
  // The widgets the person chose, in their order; the last card is the way
  // to choose them, and a long press on any widget opens the same sheet.
  const [chosen, setChosen] = useState(homeWidgets);
  const [choosing, setChoosing] = useState(false);
  const press = useLongPress(() => setChoosing(true));
  const choose = (list: WidgetId[]) => {
    setHomeWidgets(list);
    setChosen(list);
  };
  const count = (ask || offer ? 1 : 0) + chosen.length + 1;
  // The question shows itself: when it comes (a moment after the home,
  // once the phone has said whether it can), the strip starts from it.
  useLayoutEffect(() => {
    if (ask || offer) strip.current?.scrollTo({ left: 0, behavior: 'instant' });
  }, [ask, offer]);
  // The phone asks its own question; a no is remembered, and the way
  // stays open in the settings.
  const installNow = () => {
    void install().then((yes) => {
      if (!yes) installLater();
    });
  };
  const notNow = () => {
    try {
      localStorage.setItem(PUSH_LATER, '1');
    } catch {
      // No storage: it asks again at the next visit.
    }
    setLater(true);
    setAsking(false);
  };

  // Crisp at rest; while it moves, each widget fades at the line the cards
  // below are aligned to.
  const onScroll = () => {
    const el = strip.current;
    if (!el) return;
    const step = (el.scrollWidth - el.clientWidth) / (count - 1) || 1;
    const nearest = Math.round(el.scrollLeft / step);
    const moved = Math.min(1, Math.abs(el.scrollLeft - nearest * step) / 24);
    el.style.setProperty('--wa', `${(10 * moved).toFixed(1)}px`);
    el.style.setProperty('--wb', `${(10 + 34 * moved).toFixed(1)}px`);
    setAt(Math.min(count - 1, Math.max(0, nearest)));
  };

  return (
    <>
      <div class="widgets" role="group" aria-label="Widget, scorri di lato" ref={strip} onScroll={onScroll}>
        {ask && (
          <button type="button" class="glass widget press" onClick={() => setAsking(true)}>
            <span class="two-lines">
              <span>{state.push === 'off' ? 'Notifiche spente' : 'Trillo sul tuo iPhone'}</span>
              <b class="display">{state.push === 'off' ? 'Attivale per non perdere nulla' : 'Aggiungilo alla schermata Home'}</b>
            </span>
            <span class="tile accent">
              <Icon name={state.push === 'off' ? 'bell' : 'add_box'} size={19} />
            </span>
          </button>
        )}
        {offer && (
          <button type="button" class="glass widget press" onClick={installNow}>
            <span class="two-lines">
              <span>Trillo come app</span>
              <b class="display">Installalo su questo telefono</b>
            </span>
            <span class="tile accent">
              <Icon name="add_box" size={19} />
            </span>
          </button>
        )}
        {chosen.map((id) =>
          id === 'riunione' ? (
            <button key={id} type="button" class="glass widget press" onClick={() => onTab('calendar')} {...press}>
              <span class="two-lines">
                <span>{event ? startsIn(event.info.start_ms, event.info.end_ms) : 'Calendario'}</span>
                <b class="display">{event ? event.info.title : 'Nessun evento in programma'}</b>
              </span>
              <span class="tile">
                <Icon name="calendar" size={19} />
              </span>
            </button>
          ) : (
            <div key={id} class="glass widget" {...press}>
              <span class="two-lines">
                <span>Il team adesso</span>
                <b class="display">
                  {others.length === 0
                    ? 'Ancora nessun collega'
                    : online.length === 0
                      ? 'Nessuno disponibile'
                      : online.length === 1
                        ? '1 disponibile'
                        : `${online.length} disponibili`}
                  {others.length > 0 && <span class="of"> su {others.length}</span>}
                </b>
              </span>
              <span class="stack" aria-hidden="true">
                {(online.length > 0 ? online : others).slice(0, 4).map((user) => (
                  <Avatar key={user.id} id={user.id} name={user.name} size="small" />
                ))}
              </span>
            </div>
          ),
        )}
        <div class="glass widget widget-choose">
          <span class="two-lines">
            <span>Widget della home</span>
            <b class="display">Scegli quali vedere</b>
          </span>
          <button type="button" class="button press" onClick={() => setChoosing(true)}>
            Scegli
          </button>
        </div>
      </div>
      <div class="dots" aria-hidden="true">
        {Array.from({ length: count }, (_, i) => (
          <span key={i} class={i === at ? 'on' : ''} />
        ))}
      </div>
      {asking && (
        <Sheet title="Notifiche" close={() => setAsking(false)}>
          <PushAsk session={session} state={state} done={() => setAsking(false)} later={notNow} />
        </Sheet>
      )}
      {choosing && (
        <Sheet title="Widget della home" close={() => setChoosing(false)}>
          <WidgetChoice chosen={chosen} choose={choose} />
        </Sheet>
      )}
    </>
  );
}

const WIDGET_INFO: Record<WidgetId, { title: string; line: string; icon: 'calendar' | 'people' }> = {
  riunione: { title: 'Prossima riunione', line: 'Dal calendario, con quanto manca', icon: 'calendar' },
  team: { title: 'Il team adesso', line: 'Chi è disponibile adesso', icon: 'people' },
};

/** The sheet that picks the widgets: a switch each, and a way to move one up. */
function WidgetChoice({ chosen, choose }: { chosen: WidgetId[]; choose: (list: WidgetId[]) => void }) {
  // Shown ones first, in their order; then the hidden ones.
  const all = [...chosen, ...WIDGETS.filter((id) => !chosen.includes(id))];
  const toggle = (id: WidgetId, on: boolean) =>
    choose(on ? all.filter((w) => w === id || chosen.includes(w)) : chosen.filter((w) => w !== id));
  const up = (id: WidgetId) => {
    const at = chosen.indexOf(id);
    if (at <= 0) return;
    choose([...chosen.slice(0, at - 1), id, chosen[at - 1]!, ...chosen.slice(at + 1)]);
  };
  return (
    <>
      <div class="sheet-head">
        <h2>Widget della home</h2>
        <p>Scegli quali vedere in cima alle chat. Vale solo su questo telefono.</p>
      </div>
      <div class="widget-picks">
        {all.map((id) => {
          const on = chosen.includes(id);
          const info = WIDGET_INFO[id];
          return (
            <div key={id} class={`widget-pick${on ? '' : ' off'}`}>
              <span class="tile">
                <Icon name={info.icon} size={19} />
              </span>
              <label class="two-lines" for={`widget-${id}`}>
                <b>{info.title}</b>
                <span>{info.line}</span>
              </label>
              {on && chosen.indexOf(id) > 0 && (
                <button type="button" class="widget-up press" aria-label={`Sposta in su ${info.title}`} onClick={() => up(id)}>
                  <Icon name="down" size={17} />
                </button>
              )}
              <input
                id={`widget-${id}`}
                type="checkbox"
                role="switch"
                class="switch"
                checked={on}
                onChange={(e) => toggle(id, e.currentTarget.checked)}
              />
            </div>
          );
        })}
      </div>
      {chosen.length === 0 && <p class="note">Nessun widget: in cima resta solo la scheda per sceglierli.</p>}
    </>
  );
}

// ---- the list of chats ------------------------------------------------------

function ChatList({
  session,
  state,
  go,
  unread,
  trilli,
}: {
  session: Session;
  state: State;
  go: (route: Route) => void;
  unread: number;
  trilli: number;
}) {
  const [searching, setSearching] = useState(false);
  const [query, setQuery] = useState('');
  const [failure, setFailure] = useState('');
  // The chat whose choices (pin, mute, read) are open.
  const [about, setAbout] = useState<string | null>(null);
  // A deletion waiting for a yes, on the chat of `about`.
  const [confirm, setConfirm] = useState<'me' | 'leave' | 'all' | null>(null);
  // The list shows the archived chats instead of the others.
  const [archive, setArchive] = useState(false);
  const shaking = useRing(state.ring);
  const me = state.account?.user_id;
  const aboutChat = state.chats.find((chat) => chat.id === about);
  const choose = (what: string, work: Promise<void>) => {
    setAbout(null);
    setConfirm(null);
    setFailure('');
    work.catch(() => setFailure(`${what}: riprova tra un momento.`));
  };

  const wanted = query.trim().toLocaleLowerCase('it');
  // A search looks everywhere, archived chats included.
  const chats = useMemo(
    () =>
      state.chats.filter((chat) =>
        wanted ? chat.title.toLocaleLowerCase('it').includes(wanted) : chat.archived === archive,
      ),
    [state.chats, wanted, archive],
  );
  const archivedCount = state.chats.filter((chat) => chat.archived).length;
  const closeAbout = () => {
    setAbout(null);
    setConfirm(null);
  };
  // While searching, also the colleagues I have no chat with yet.
  const people = useMemo(() => {
    if (!wanted) return [];
    const known = new Set(
      state.chats.filter((chat) => chat.kind === 'direct').flatMap((chat) => chat.members),
    );
    return state.users.filter(
      (user) => user.id !== me && !known.has(user.id) && user.name.toLocaleLowerCase('it').includes(wanted),
    );
  }, [state.chats, state.users, wanted, me]);

  const label =
    (unread > 0 ? `${unread} non letti` : 'Tutto letto') +
    (trilli > 0 ? ` · ${trilli} ${trilli === 1 ? 'trillo' : 'trilli'}` : '');

  const closeSearch = () => {
    setSearching(false);
    setQuery('');
  };
  const write = async (user: User) => {
    setFailure('');
    try {
      go({ name: 'chat', id: await session.direct(user.id) });
    } catch {
      setFailure(`Non riesco ad aprire la chat con ${user.name}: controlla la connessione e riprova.`);
    }
  };

  return (
    <section class="card panel" aria-label="Conversazioni">
      {searching ? (
        <div class="search pop">
          <Icon name="search" size={19} />
          <label class="sr" for="cerca">
            Cerca persone e chat
          </label>
          <input
            id="cerca"
            value={query}
            onInput={(e) => setQuery(e.currentTarget.value)}
            placeholder="Cerca persone e chat"
            enterkeyhint="search"
            autocomplete="off"
            // The field was asked for with a tap: the keyboard may come up.
            ref={(input) => input?.focus()}
          />
          <button type="button" class="icon press" aria-label="Chiudi la ricerca" onClick={closeSearch}>
            <Icon name="close" size={20} />
          </button>
        </div>
      ) : (
        <header class="panel-head">
          <h2>Chat</h2>
          <span class="count" role="status">
            {state.live ? label : 'Senza connessione'}
          </span>
          <button type="button" class="icon soft press" aria-label="Cerca persone e chat" onClick={() => setSearching(true)}>
            <Icon name="search" size={19} />
          </button>
          <button type="button" class="icon soft press" aria-label="Nuova chat o gruppo" onClick={() => go({ name: 'new' })}>
            <Icon name="pencil" size={18} />
          </button>
        </header>
      )}
      <div class="list fade">
        {archive && !wanted && (
          <div class="archive-head">
            <button type="button" class="icon soft press" aria-label="Torna alle chat" onClick={() => setArchive(false)}>
              <Icon name="back" size={20} />
            </button>
            <h3>Archiviate</h3>
          </div>
        )}
        {!archive && !wanted && archivedCount > 0 && archivedRow() && (
          <button type="button" class="chat-row archive-row press" onClick={() => setArchive(true)}>
            <span class="archive-mark" aria-hidden="true">
              <Icon name="archive" size={21} />
            </span>
            <span class="chat-row-text">
              <span class="chat-row-top">
                <b>Archiviate</b>
                <span class="archive-count">{archivedCount}</span>
              </span>
            </span>
          </button>
        )}
        {chats.map((chat) => (
          <ChatRow
            key={chat.id}
            chat={chat}
            state={state}
            shaking={shaking === chat.id}
            open={() => go({ name: 'chat', id: chat.id })}
            more={() => setAbout(chat.id)}
          />
        ))}
        {people.map((user) => (
          <button key={user.id} type="button" class="chat-row press" onClick={() => write(user)}>
            <Avatar id={user.id} name={user.name} size="row" presence={user.presence} />
            <span class="chat-row-text">
              <span class="chat-row-top">
                <b>{user.name}</b>
              </span>
              <span class="chat-row-bottom">
                <span class="preview">Inizia una chat</span>
              </span>
            </span>
          </button>
        ))}
        {wanted && chats.length === 0 && people.length === 0 && <p class="nothing">Nessuna chat o persona con questo nome.</p>}
        {!wanted && !archive && state.chats.length === 0 && (
          <p class="nothing">Ancora nessuna chat. Tocca la matita qui sopra per scrivere a qualcuno.</p>
        )}
        {failure && (
          <p class="nothing" role="alert">
            {failure}
          </p>
        )}
        {archive && !wanted && (
          <p class="hint tip">
            {chats.length === 0
              ? 'Nessuna chat archiviata.'
              : 'Tornano tra le altre quando arriva un messaggio nuovo o un trillo, tranne le chat silenziate.'}
          </p>
        )}
        {!archive && !wanted && state.chats.length > 0 && (
          <p class="hint tip">Tieni premuta una chat per fissarla, silenziarla, archiviarla o eliminarla.</p>
        )}
      </div>
      {aboutChat && (
        <Sheet title={aboutChat.title} close={closeAbout}>
          {confirm ? (
            <Confirm
              chat={aboutChat}
              what={confirm}
              back={() => setConfirm(null)}
              go={() =>
                confirm === 'all'
                  ? choose('Il gruppo non è stato eliminato', session.deleteForEveryone(aboutChat.id))
                  : choose('La chat non è stata eliminata', session.deleteForMe(aboutChat.id))
              }
            />
          ) : (
            <>
              <div class="sheet-head">
                <h2>{aboutChat.title}</h2>
              </div>
              <div class="choices">
                <Choice
                  icon={<Icon name="pin" size={20} />}
                  label={aboutChat.pinned ? 'Non tenerla più in alto' : 'Fissa in alto'}
                  onClick={() => choose('La chat non è stata spostata', session.setPinned(aboutChat.id, !aboutChat.pinned))}
                />
                <Choice
                  icon={<Icon name={aboutChat.muted ? 'bell' : 'mute'} size={20} />}
                  label={aboutChat.muted ? 'Riattiva gli avvisi' : 'Silenzia'}
                  onClick={() => choose('La chat non è stata silenziata', session.setMuted(aboutChat.id, !aboutChat.muted))}
                />
                {(aboutChat.unread > 0 || aboutChat.trillo) && (
                  <Choice
                    icon={<Icon name="eye" size={20} />}
                    label="Segna come letta"
                    onClick={() => choose('La chat non è stata segnata come letta', session.markRead(aboutChat.id))}
                  />
                )}
                <Choice
                  icon={<Icon name="archive" size={20} />}
                  label={aboutChat.archived ? "Togli dall'archivio" : 'Archivia'}
                  onClick={() =>
                    choose('La chat non è stata archiviata', session.setArchived(aboutChat.id, !aboutChat.archived))
                  }
                />
                {(aboutChat.kind === 'direct' || (aboutChat.kind === 'group' && !aboutChat.active)) && (
                  <Choice
                    icon={<Icon name="trash" size={20} />}
                    label={aboutChat.kind === 'direct' ? 'Elimina per me' : "Togli dall'elenco"}
                    danger
                    onClick={() => setConfirm('me')}
                  />
                )}
                {aboutChat.kind === 'group' && aboutChat.active && (
                  <Choice icon={<Icon name="leave" size={20} />} label="Esci ed elimina per me" danger onClick={() => setConfirm('leave')} />
                )}
                {aboutChat.kind === 'group' && aboutChat.active && aboutChat.owner === me && (
                  <Choice
                    icon={<Icon name="trash" size={20} />}
                    label="Elimina il gruppo per tutti"
                    danger
                    onClick={() => setConfirm('all')}
                  />
                )}
                {aboutChat.kind === 'team' && (
                  <p class="hint">Il gruppo di tutto il team non si può lasciare né eliminare.</p>
                )}
              </div>
            </>
          )}
        </Sheet>
      )}
    </section>
  );
}

/** The yes asked before a chat goes: what happens, and to whom. */
function Confirm({
  chat,
  what,
  back,
  go,
}: {
  chat: Chat;
  what: 'me' | 'leave' | 'all';
  back: () => void;
  go: () => void;
}) {
  const first = chat.title.split(' ')[0];
  const [title, body, action] =
    what === 'all'
      ? [
          `Eliminare «${chat.title}» per tutti?`,
          'Il gruppo, i messaggi, le foto e i file spariscono per tutti i membri, su ogni dispositivo. Non si può annullare.',
          'Elimina per tutti',
        ]
      : what === 'leave'
        ? [
            `Uscire da «${chat.title}»?`,
            'Esci dal gruppo e la sua cronologia sparisce dai tuoi dispositivi. Gli altri vedono che sei uscito e continuano a scriversi.',
            'Esci ed elimina',
          ]
        : chat.kind === 'direct'
          ? [
              `Eliminare la chat con ${first}?`,
              `I messaggi spariscono da questo telefono e dagli altri tuoi dispositivi. ${first} continua a vederli. Se ti riscrive, la chat riappare, vuota.`,
              'Elimina per me',
            ]
          : [`Togliere «${chat.title}» dall'elenco?`, 'La sua cronologia sparisce dai tuoi dispositivi.', 'Elimina per me'];
  return (
    <>
      <div class="sheet-head">
        <h2>{title}</h2>
        <p>{body}</p>
      </div>
      <div class="sheet-actions">
        <button type="button" class="wide danger press" onClick={go}>
          {action}
        </button>
        <button type="button" class="wide soft press" onClick={back}>
          Annulla
        </button>
      </div>
    </>
  );
}

function ChatRow({
  chat,
  state,
  shaking,
  open,
  more,
}: {
  chat: Chat;
  state: State;
  shaking: boolean;
  open: () => void;
  /** Opens the choices about this chat. */
  more: () => void;
}) {
  const other = otherOf(chat, state);
  const press = useLongPress(more);
  return (
    <button
      type="button"
      class={`chat-row press${chat.trillo ? ' trillo' : ''}${chat.unread > 0 ? ' unread' : ''}${shaking ? ' shake' : ''}`}
      onClick={open}
      {...press}
    >
      <Avatar id={other?.id ?? chat.id} name={chat.title} size="row" presence={other?.presence} />
      <span class="chat-row-text">
        <span class="chat-row-top">
          <b>{chat.title}</b>
          {chat.pinned && (
            <span class="row-mark" role="img" aria-label="Fissata in alto">
              <Icon name="pin" size={13} stroke={2.2} />
            </span>
          )}
          {chat.muted && (
            <span class="row-mark" role="img" aria-label="Silenziata">
              <Icon name="mute" size={13} stroke={2.2} />
            </span>
          )}
          <time>{shortTime(chat.last_at)}</time>
        </span>
        <span class="chat-row-bottom">
          <span class="preview">{chat.trillo ? 'Ti ha mandato un trillo' : chat.last_preview}</span>
          {chat.trillo ? (
            <span class="bell">
              <Icon name="bell" size={17} stroke={2.4} />
            </span>
          ) : (
            chat.unread > 0 && <span class={`pill${chat.muted ? ' muted' : ''}`}>{chat.unread > 99 ? '99+' : chat.unread}</span>
          )}
        </span>
      </span>
    </button>
  );
}

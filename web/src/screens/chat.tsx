// One conversation: the messages slide under two glass bars, the name at
// the top and the message field at the bottom.

import { useEffect, useMemo, useRef, useState } from 'preact/hooks';

import type { Chat, FileRef, Message } from '../engine/protocol';
import { clock, dayLabel, daysAgo, isOnline, presenceDot, presenceLabel } from '../format';
import { documentKind } from '../docs/kind';
import { LARGEST_FILE, SWISS_TRANSFER, durationLabel, isPicture } from '../media';
import { domainOf, firstLink } from '../links';
import { type Outgoing, type ReadyPreview, type Session, type State, words } from '../session';
import { Avatar } from '../ui/avatar';
import { useBackToClose, useRing } from '../ui/hooks';
import { Icon } from '../ui/icons';
import { Choice, Sheet } from '../ui/sheet';
import { LONGEST_SECONDS, Recorder } from '../voice';
import { Bubble, type BubbleItem, usePlayer } from './bubbles';
import { DocumentViewer } from './document';
import { EventForm } from './events';
import { otherOf } from './home';

/** Messages of one person this close together read as one turn. */
const SAME_TURN_MS = 5 * 60_000;
/**
 * A trillo is a tap on the shoulder, not a drum roll: one a minute per
 * person in each chat (`TRILLO_INTERVAL_MS` in trillo-protocol).
 */
const TRILLO_INTERVAL_MS = 60_000;
/** The reactions one tap away; any other emoji comes from the keyboard. */
const QUICK_REACTIONS = ['👍', '❤️', '😂', '😮', '😢', '🙏'];
/** The most answers a poll takes. */
const MOST_OPTIONS = 8;

type Item =
  | { kind: 'day'; key: string; label: string }
  | { kind: 'line'; key: string; text: string }
  | ({ kind: 'bubble'; key: string } & BubbleItem);

/** What lies over the conversation, if anything does. */
type Over =
  | { kind: 'actions'; message: Message }
  | { kind: 'delete'; message: Message }
  | { kind: 'forward'; message: Message }
  | { kind: 'attach' }
  | { kind: 'call' }
  | { kind: 'profile' }
  | { kind: 'poll' }
  | { kind: 'event' }
  | { kind: 'trilli' };

function firstName(name: string): string {
  return name.split(/\s+/u)[0] ?? name;
}

/** The messages as the rows to draw: days, turns, lines of the system. */
function rows(messages: Message[], state: State): Item[] {
  const me = state.account?.user_id;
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
    // Trilli do not fill the chat: they are counted by the bell, a day at a time.
    if (message.content.type === 'trillo') continue;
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
  const me = state.account?.user_id;

  const [draft, setDraft] = useState('');
  const [sending, setSending] = useState(false);
  const [shook, setShook] = useState(false);
  const [failure, setFailure] = useState('');
  const [over, setOver] = useState<Over | null>(null);
  const [replyTo, setReplyTo] = useState<Message | null>(null);
  const [editing, setEditing] = useState<Message | null>(null);
  const [viewing, setViewing] = useState<FileRef | null>(null);
  const [recorder, setRecorder] = useState<Recorder | null>(null);
  // The preview of the first link being written: read by the server for
  // this phone (a browser cannot read other sites), kept by address.
  const [previews, setPreviews] = useState<Record<string, ReadyPreview | 'loading' | 'failed'>>({});
  const [dropped, setDropped] = useState('');
  // Call messages show how the call went: that comes from the call history.
  useEffect(() => {
    if (state.calls === null) session.loadCalls().catch(() => {});
  }, [session, state.calls]);
  const linkUrl = editing ? null : firstLink(draft);
  const preview = linkUrl && linkUrl !== dropped ? previews[linkUrl] : undefined;
  useEffect(() => {
    if (!linkUrl || previews[linkUrl]) return;
    // Read once the address has stopped changing under the fingers.
    const timer = setTimeout(() => {
      setPreviews((all) => ({ ...all, [linkUrl]: 'loading' }));
      session.preview(linkUrl).then(
        (ready) => setPreviews((all) => ({ ...all, [linkUrl]: ready })),
        () => setPreviews((all) => ({ ...all, [linkUrl]: 'failed' })),
      );
    }, 600);
    return () => clearTimeout(timer);
  }, [linkUrl]);
  const linkShown = preview === 'loading' || (preview !== undefined && preview !== 'failed');
  const scroller = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const gallery = useRef<HTMLInputElement>(null);
  const camera = useRef<HTMLInputElement>(null);
  const shaking = useRing(state.ring) === chatId || shook;
  const player = usePlayer(session, setFailure);

  const messages = open?.messages ?? [];
  const items = useMemo(() => rows(messages, state), [open?.messages, state]);
  const today = useToday();
  const trilli = useMemo(() => todaysTrilli(messages, today), [open?.messages, today]);

  // The list is laid out from the bottom: zero is the latest message.
  const toLatest = () => scroller.current?.scrollTo({ top: 0 });
  const close = () => setOver(null);
  /** Runs something that goes to the server; says so if it does not leave. */
  const attempt = async (what: string, work: () => Promise<void>) => {
    setFailure('');
    try {
      await work();
    } catch (error) {
      setFailure(`${what}: ${words(error)}`);
    }
  };

  const send = (e: Event) => {
    e.preventDefault();
    const text = draft.trim();
    if (!text) return;
    setDraft('');
    if (editing) {
      const target = editing.content.id;
      setEditing(null);
      if (text !== editing.content.text) void attempt('La modifica non è partita', () => session.edit(target, text));
      return;
    }
    const ready = preview !== undefined && preview !== 'loading' && preview !== 'failed' ? preview : undefined;
    session.send(text, replyTo?.content.id, ready && firstLink(text) === ready.page.url ? ready : undefined);
    setDropped('');
    setReplyTo(null);
    toLatest();
  };

  /** Starts a call in this chat, or enters the one a message tells of. */
  const call = (video: boolean, announce: boolean, id?: string) => {
    close();
    void attempt('La chiamata non è partita', () => session.enterCall(chatId, video, announce, id));
  };

  const trillo = async () => {
    const left = trilloLeft(chat?.my_trillo_at ?? null, Date.now());
    if (left > 0) {
      setFailure(`Un trillo al minuto: il prossimo tra ${secondsLabel(left)}.`);
      return;
    }
    if (sending) return;
    setSending(true);
    setShook(true);
    setFailure('');
    setTimeout(() => setShook(false), 600);
    try {
      await session.trillo();
      toLatest();
    } catch {
      setFailure('Il trillo non è partito: controlla la connessione e riprova.');
    } finally {
      setSending(false);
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
    setReplyTo(null);
    setEditing(null);
    setDraft('');
  }, [chatId]);
  // Leaving the conversation lets the microphone go.
  useEffect(() => () => recorder?.cancel(), [recorder]);

  const onFiles = (e: Event) => {
    const input = e.currentTarget as HTMLInputElement;
    setFailure('');
    for (const file of input.files ?? []) {
      if (file.size > LARGEST_FILE) {
        // Too big for Trillo: SwissTransfer takes it, and its link comes
        // back here with a preview.
        const go = window.confirm(
          `«${file.name}» supera i 50 MB che Trillo invia. Vuoi aprire SwissTransfer? ` +
            'È gratuito, senza account, fino a 50 GB: carica lì il file e incolla qui il link.',
        );
        if (go) window.open(SWISS_TRANSFER, '_blank', 'noopener');
        continue;
      }
      try {
        session.sendFile(file);
      } catch (error) {
        setFailure(words(error));
      }
    }
    input.value = '';
    toLatest();
  };

  const record = async () => {
    setFailure('');
    try {
      setRecorder(await Recorder.start());
    } catch (error) {
      setFailure(words(error));
    }
  };
  const endRecording = async (keep: boolean) => {
    const recording = recorder;
    if (!recording) return;
    setRecorder(null);
    if (!keep) return;
    try {
      session.sendVoice(await recording.stop());
      toLatest();
    } catch (error) {
      setFailure(words(error));
    }
  };

  const startReply = (message: Message) => {
    setEditing(null);
    setReplyTo(message);
    close();
    field.current?.focus();
  };
  const startEdit = (message: Message) => {
    setReplyTo(null);
    setEditing(message);
    setDraft(message.content.text ?? '');
    close();
    field.current?.focus();
  };
  const endContext = () => {
    if (editing) setDraft('');
    setEditing(null);
    setReplyTo(null);
  };

  const short = chat ? (group ? chat.title : firstName(chat.title)) : '';
  const canWrite = chat?.active !== false;
  const context = editing ?? replyTo;
  const contextWho = context
    ? context.sender === me
      ? 'te'
      : firstName(state.users.find((user) => user.id === context.sender)?.name ?? 'qualcuno')
    : '';

  return (
    <main
      class={`app conversation pop${context && !recorder ? ' has-context' : ''}${linkShown && !recorder ? ' has-link' : ''}`}
    >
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
              case 'bubble':
                return (
                  <Bubble
                    key={item.key}
                    item={item}
                    group={group}
                    others={others}
                    sender={state.users.find((user) => user.id === item.message.sender)?.name ?? 'Qualcuno'}
                    session={session}
                    state={state}
                    messages={messages}
                    player={player}
                    act={(message) => canWrite && setOver({ kind: 'actions', message })}
                    reply={canWrite ? startReply : undefined}
                    view={setViewing}
                    call={canWrite ? (video, id) => call(video, false, id) : undefined}
                    fail={setFailure}
                  />
                );
            }
          })}
          {open?.outgoing.map((out) => (
            <Pending
              key={out.key}
              out={out}
              retry={() => void session.retry(out.key)}
              drop={() => session.drop(out.key)}
            />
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
        {chat && !group && other ? (
          // In a chat for two, the person's round and name open their profile.
          <button
            type="button"
            class="bar-who press"
            aria-label={`Profilo di ${chat.title}`}
            onClick={() => setOver({ kind: 'profile' })}
          >
            <Avatar id={other.id} name={chat.title} size="bar" presence={other.presence} />
            <span class="bar-text">
              <h1>{chat.title}</h1>
              <p>{subtitle(chat, state)}</p>
            </span>
          </button>
        ) : (
          <>
            {chat && <Avatar id={other?.id ?? chat.id} name={chat.title} size="bar" presence={other?.presence} />}
            <div class="bar-text">
              <h1>{chat?.title ?? 'Chat'}</h1>
              {chat && <p>{subtitle(chat, state)}</p>}
            </div>
          </>
        )}
        {chat && canWrite && (
          <button type="button" class="icon press" aria-label="Chiama" onClick={() => setOver({ kind: 'call' })}>
            <Icon name="call" size={19} />
          </button>
        )}
        {chat && canWrite && (
          <NudgeButton
            last={chat.my_trillo_at}
            busy={sending}
            count={trilli.length}
            onPress={() => setOver({ kind: 'trilli' })}
          />
        )}
      </header>

      {!canWrite ? (
        <p class="glass composer closed">Non fai più parte di questa chat.</p>
      ) : recorder ? (
        <Recording recorder={recorder} end={(keep) => void endRecording(keep)} />
      ) : (
        <form class="glass composer" onSubmit={send}>
          {linkShown && linkUrl && (
            <div class="link-draft pop">
              <span
                class="link-thumb"
                aria-hidden="true"
                style={preview !== 'loading' && preview?.picture ? undefined : { background: 'var(--card-2)' }}
              >
                {preview !== 'loading' && preview?.picture ? (
                  <LocalPicture bytes={preview.picture} />
                ) : (
                  domainOf(linkUrl).slice(0, 1).toUpperCase()
                )}
              </span>
              <span class="two-lines">
                <small>{preview === 'loading' ? 'Preparo l’anteprima…' : 'Anteprima del link'}</small>
                <b>{preview !== 'loading' && preview ? preview.page.title : linkUrl}</b>
                <span>{preview !== 'loading' && preview?.page.site ? preview.page.site : domainOf(linkUrl)}</span>
              </span>
              <button
                type="button"
                class="icon press"
                aria-label="Togli l’anteprima, invia solo il link"
                onPointerDown={(e) => e.preventDefault()}
                onClick={() => setDropped(linkUrl)}
              >
                <Icon name="close" size={18} />
              </button>
            </div>
          )}
          {context && (
            <div class="context">
              <Icon name={editing ? 'pencil' : 'reply'} size={16} stroke={2.2} />
              <span class="two-lines">
                <b>{editing ? 'Modifica il messaggio' : `Rispondi a ${contextWho}`}</b>
                <span>{context.preview}</span>
              </span>
              <button
                type="button"
                class="icon press"
                aria-label={editing ? 'Lascia la modifica' : 'Lascia la risposta'}
                onClick={endContext}
              >
                <Icon name="close" size={18} />
              </button>
            </div>
          )}
          {!editing && (
            <button
              type="button"
              class="icon quiet press"
              aria-label="Allega file, foto, sondaggio o riunione"
              onClick={() => setOver({ kind: 'attach' })}
            >
              <Icon name="plus" />
            </button>
          )}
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
          {draft.trim() ? (
            <button
              type="submit"
              class="icon primary press pop"
              aria-label={editing ? 'Salva la modifica' : 'Invia'}
              // The tap must not take the keyboard away.
              onPointerDown={(e) => e.preventDefault()}
            >
              <Icon name={editing ? 'check' : 'send'} size={18} stroke={2.2} />
            </button>
          ) : (
            !editing && (
              <button
                type="button"
                class="icon primary press"
                aria-label="Registra un messaggio vocale"
                onClick={() => void record()}
              >
                <Icon name="mic" size={19} stroke={2.2} />
              </button>
            )
          )}
          {/* Pictures and videos open the phone's gallery (Android's photo
              picker, which asks no permission); the camera takes a new
              one; anything else goes through the phone's files. */}
          <input
            ref={gallery}
            type="file"
            accept="image/*,video/*"
            multiple
            hidden
            onChange={onFiles}
            aria-hidden="true"
            tabIndex={-1}
          />
          <input
            ref={camera}
            type="file"
            accept="image/*"
            capture="environment"
            hidden
            onChange={onFiles}
            aria-hidden="true"
            tabIndex={-1}
          />
          <input ref={picker} type="file" multiple hidden onChange={onFiles} aria-hidden="true" tabIndex={-1} />
        </form>
      )}

      {viewing &&
        (isPicture(viewing) || documentKind(viewing) === 'other' ? (
          <Viewer file={viewing} session={session} close={() => setViewing(null)} fail={setFailure} />
        ) : (
          <DocumentViewer
            file={viewing}
            kind={documentKind(viewing) as 'pdf' | 'text'}
            session={session}
            close={() => setViewing(null)}
          />
        ))}

      {over && (
        <Sheet title={SHEET_TITLES[over.kind]} close={close}>
          {over.kind === 'actions' && (
            <Actions
              message={over.message}
              mine={over.message.sender === me}
              me={me}
              react={(emoji) => {
                close();
                void attempt('La reazione non è partita', () => session.react(over.message.content.id, emoji));
              }}
              reply={() => startReply(over.message)}
              forward={() => setOver({ kind: 'forward', message: over.message })}
              copy={() => {
                close();
                void attempt('Il testo non si è potuto copiare', () =>
                  navigator.clipboard.writeText(over.message.content.text ?? ''),
                );
              }}
              save={() => {
                close();
                void attempt('Il file non si è potuto scaricare', () => session.media.save(over.message.content.file!));
              }}
              edit={() => startEdit(over.message)}
              remove={() => setOver({ kind: 'delete', message: over.message })}
              cancelEvent={() => {
                close();
                void attempt('La riunione non è stata annullata', () =>
                  session.cancelEvent(chatId, over.message.content.id),
                );
              }}
            />
          )}
          {over.kind === 'delete' && (
            <>
              <div class="sheet-head">
                <h2>Eliminare il messaggio?</h2>
                <p>
                  {withdrawable(over.message, me)
                    ? '«Elimina per tutti» lo toglie a tutti e nella chat resta scritto che è stato eliminato. «Elimina per me» lo toglie solo dai tuoi dispositivi.'
                    : 'Sparisce dai tuoi dispositivi. Gli altri continuano a vederlo.'}
                </p>
              </div>
              <div class="sheet-actions">
                {withdrawable(over.message, me) && (
                  <button
                    type="button"
                    class="wide danger press"
                    onClick={() => {
                      close();
                      void attempt('Il messaggio non è stato eliminato', () => session.remove(over.message.content.id));
                    }}
                  >
                    Elimina per tutti
                  </button>
                )}
                <button
                  type="button"
                  class={`wide ${withdrawable(over.message, me) ? 'soft' : 'danger'} press`}
                  onClick={() => {
                    close();
                    void attempt('Il messaggio non è stato eliminato', () => session.hide(over.message.content.id));
                  }}
                >
                  Elimina per me
                </button>
                <button type="button" class="wide soft press" onClick={close}>
                  Annulla
                </button>
              </div>
            </>
          )}
          {over.kind === 'forward' && (
            <Forward
              state={state}
              from={chatId}
              pick={(to) => {
                close();
                void attempt('Il messaggio non è stato inoltrato', () => session.forward(over.message, to.id));
              }}
            />
          )}
          {over.kind === 'attach' && (
            <div class="choices">
              {/* Each asked for with this very tap, or the phone does not open it. */}
              <Choice
                icon={<Icon name="picture" size={20} />}
                label="Foto e video"
                onClick={() => {
                  gallery.current?.click();
                  close();
                }}
              />
              <Choice
                icon={<Icon name="camera" size={20} />}
                label="Fotocamera"
                onClick={() => {
                  camera.current?.click();
                  close();
                }}
              />
              <Choice
                icon={<Icon name="file" size={20} />}
                label="Documento"
                onClick={() => {
                  picker.current?.click();
                  close();
                }}
              />
              <Choice icon={<Icon name="poll" size={20} />} label="Sondaggio" onClick={() => setOver({ kind: 'poll' })} />
              <Choice icon={<Icon name="calendar" size={20} />} label="Riunione" onClick={() => setOver({ kind: 'event' })} />
            </div>
          )}
          {over.kind === 'call' && (
            <div class="choices">
              <Choice icon={<Icon name="call" size={20} />} label="Chiamata" onClick={() => call(false, true)} />
              <Choice icon={<Icon name="video" size={20} />} label="Videochiamata" onClick={() => call(true, true)} />
            </div>
          )}
          {over.kind === 'profile' && other && (
            <div class="person-card">
              <Avatar id={other.id} name={other.name} size="profile" presence={other.presence} />
              <h2>{other.name}</h2>
              <p class="person-presence">
                <span class={`status-dot status-${presenceDot(other.presence) ?? 'none'}`} />
                {presenceLabel(other.presence)}
              </p>
              {other.status && <p class="person-status">{other.status}</p>}
              {canWrite && (
                <div class="person-actions">
                  <button type="button" class="press" onClick={() => call(false, true)}>
                    <Icon name="call" size={20} />
                    Chiama
                  </button>
                  <button type="button" class="press" onClick={() => call(true, true)}>
                    <Icon name="video" size={20} />
                    Video
                  </button>
                  <button
                    type="button"
                    class="press nudge"
                    disabled={sending}
                    onClick={() => {
                      close();
                      void trillo();
                    }}
                  >
                    <Icon name="bell" size={20} stroke={2.2} />
                    Trillo
                  </button>
                </div>
              )}
            </div>
          )}
          {over.kind === 'trilli' && chat && (
            <TrilliToday
              trilli={trilli}
              me={me}
              name={(id) => firstName(state.users.find((user) => user.id === id)?.name ?? 'Qualcuno')}
              other={group ? undefined : firstName(chat.title)}
              last={chat.my_trillo_at}
              busy={sending}
              send={() => {
                close();
                void trillo();
              }}
            />
          )}
          {over.kind === 'poll' && (
            <PollForm
              create={async (question, options, multiple) => {
                await session.poll(question, options, multiple);
                close();
                toLatest();
              }}
            />
          )}
          {over.kind === 'event' && (
            <EventForm
              session={session}
              chat={chatId}
              done={() => {
                close();
                toLatest();
              }}
            />
          )}
        </Sheet>
      )}
    </main>
  );
}

const SHEET_TITLES: Record<Over['kind'], string> = {
  actions: 'Cosa fare con il messaggio',
  delete: 'Eliminare il messaggio?',
  forward: 'Inoltra a',
  attach: 'Allega',
  call: 'Chiama',
  profile: 'Profilo',
  poll: 'Nuovo sondaggio',
  event: 'Programma riunione',
  trilli: 'Trilli di oggi',
};

// ---- what can be done with a message --------------------------------------------

/** What I wrote or sent can be taken back for everybody (a meeting is called off instead). */
function withdrawable(message: Message, me: string | undefined): boolean {
  return (
    message.sender === me && ['text', 'file', 'voice', 'sticker', 'poll'].includes(message.content.type)
  );
}

function Actions({
  message,
  mine,
  me,
  react,
  reply,
  forward,
  copy,
  save,
  edit,
  remove,
  cancelEvent,
}: {
  message: Message;
  mine: boolean;
  me: string | undefined;
  react: (emoji: string) => void;
  reply: () => void;
  forward: () => void;
  copy: () => void;
  save: () => void;
  edit: () => void;
  remove: () => void;
  cancelEvent: () => void;
}) {
  const type = message.content.type;
  const text = type === 'text';
  const file = type === 'file' && message.content.file !== undefined;
  const forwardable = text || ['file', 'voice', 'sticker'].includes(type);
  const liveEvent =
    type === 'event' && message.event !== null && !message.event.cancelled && message.event.info.end_ms > Date.now();
  return (
    <>
      <div class="quick" role="group" aria-label="Reagisci">
        {QUICK_REACTIONS.map((emoji) => {
          const own = message.reactions.some((reaction) => reaction.emoji === emoji && me !== undefined && reaction.users.includes(me));
          return (
            <button
              key={emoji}
              type="button"
              class={`press${own ? ' own' : ''}`}
              aria-pressed={own}
              aria-label={`Reagisci con ${emoji}`}
              onClick={() => react(emoji)}
            >
              {emoji}
            </button>
          );
        })}
      </div>
      <div class="choices">
        <Choice icon={<Icon name="reply" size={20} />} label="Rispondi" onClick={reply} />
        {forwardable && <Choice icon={<Icon name="forward" size={20} />} label="Inoltra" onClick={forward} />}
        {text && <Choice icon={<Icon name="copy" size={20} />} label="Copia il testo" onClick={copy} />}
        {file && <Choice icon={<Icon name="download" size={20} />} label="Scarica" onClick={save} />}
        {mine && text && <Choice icon={<Icon name="pencil" size={20} />} label="Modifica" onClick={edit} />}
        {mine && liveEvent && (
          <Choice icon={<Icon name="close" size={20} />} label="Annulla la riunione" danger onClick={cancelEvent} />
        )}
        <Choice icon={<Icon name="trash" size={20} />} label="Elimina" danger onClick={remove} />
      </div>
    </>
  );
}

function Forward({ state, from, pick }: { state: State; from: string; pick: (chat: Chat) => void }) {
  const chats = state.chats.filter((chat) => chat.active && chat.id !== from);
  return (
    <>
      <div class="sheet-head">
        <h2>Inoltra a</h2>
      </div>
      <div class="sheet-list">
        {chats.map((chat) => {
          const other = otherOf(chat, state);
          return (
            <button key={chat.id} type="button" class="person press" onClick={() => pick(chat)}>
              <Avatar id={other?.id ?? chat.id} name={chat.title} size="row" presence={other?.presence} />
              <span class="two-lines">
                <b>{chat.title}</b>
                <span>{chat.kind === 'direct' ? 'Chat a due' : chat.kind === 'team' ? 'Tutto il team' : 'Gruppo'}</span>
              </span>
            </button>
          );
        })}
        {chats.length === 0 && <p class="nothing">Non hai altre chat a cui inoltrarlo.</p>}
      </div>
    </>
  );
}

function PollForm({ create }: { create: (question: string, options: string[], multiple: boolean) => Promise<void> }) {
  const [question, setQuestion] = useState('');
  const [options, setOptions] = useState(['', '']);
  const [multiple, setMultiple] = useState(false);
  const [failure, setFailure] = useState('');
  const [sending, setSending] = useState(false);

  const submit = async (e: Event) => {
    e.preventDefault();
    const filled = options.map((option) => option.trim()).filter((option) => option.length > 0);
    if (!question.trim() || filled.length < 2) {
      setFailure('Servono una domanda e almeno due risposte.');
      return;
    }
    setSending(true);
    setFailure('');
    try {
      await create(question.trim(), filled, multiple);
    } catch (error) {
      setFailure(`Il sondaggio non è partito: ${words(error)}`);
      setSending(false);
    }
  };

  return (
    <form class="sheet-form" onSubmit={submit}>
      <h2>Nuovo sondaggio</h2>
      <label class="field">
        <span>Domanda</span>
        <input value={question} onInput={(e) => setQuestion(e.currentTarget.value)} maxLength={200} placeholder="Cena di team: quale sera?" />
      </label>
      {options.map((option, i) => (
        <label key={i} class="field">
          <span>Risposta {i + 1}</span>
          <input
            value={option}
            onInput={(e) => {
              const value = e.currentTarget.value;
              setOptions((now) => now.map((old, at) => (at === i ? value : old)));
            }}
            maxLength={100}
          />
        </label>
      ))}
      {options.length < MOST_OPTIONS && (
        <button type="button" class="wide quiet press" onClick={() => setOptions((now) => [...now, ''])}>
          <Icon name="plus" size={18} />
          Aggiungi una risposta
        </button>
      )}
      <label class="toggle">
        <input type="checkbox" checked={multiple} onChange={(e) => setMultiple(e.currentTarget.checked)} />
        <span>Si può scegliere più di una risposta</span>
      </label>
      {failure && (
        <p class="warning" role="alert">
          {failure}
        </p>
      )}
      <button type="submit" class="wide primary press" disabled={sending}>
        {sending ? 'Creo il sondaggio…' : 'Crea sondaggio'}
      </button>
    </form>
  );
}

// ---- recording, sending, looking ---------------------------------------------------

/** The message field while the microphone listens. */
function Recording({ recorder, end }: { recorder: Recorder; end: (keep: boolean) => void }) {
  const [, tick] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => {
      // At the longest a voice message can be, it goes by itself.
      if (recorder.elapsedMs() >= LONGEST_SECONDS * 1000) end(true);
      else tick((n) => n + 1);
    }, 120);
    return () => clearInterval(timer);
  }, [recorder]);
  const level = recorder.level();
  return (
    <div class="glass composer recording" role="group" aria-label="Registrazione di un messaggio vocale">
      <button type="button" class="icon quiet press" aria-label="Butta la registrazione" onClick={() => end(false)}>
        <Icon name="trash" size={20} />
      </button>
      <span class="rec-dot" aria-hidden="true" style={{ transform: `scale(${1 + level * 0.9})` }} />
      <span class="rec-time" role="timer">
        {durationLabel(recorder.elapsedMs())}
      </span>
      <span class="rec-hint">Ti ascolto…</span>
      <button type="button" class="icon primary press" aria-label="Invia il messaggio vocale" onClick={() => end(true)}>
        <Icon name="send" size={18} stroke={2.2} />
      </button>
    </div>
  );
}

function Pending({ out, retry, drop }: { out: Outgoing; retry: () => void; drop: () => void }) {
  return (
    <div class={`turn mine lead last msg${out.failed ? ' failed' : ' sending'}`}>
      <div class="turn-body">
        <div class="bubble">
          <span class="text">{out.text}</span>
        </div>
        <span class="meta">
          {out.failed ? (
            <>
              <button type="button" class="again press" onClick={retry}>
                <Icon name="retry" size={13} stroke={2.2} />
                Non inviato: riprova
              </button>
              <button type="button" class="again calm press" aria-label="Rinuncia a questo messaggio" onClick={drop}>
                <Icon name="close" size={13} stroke={2.2} />
              </button>
            </>
          ) : (
            <span>Invio…</span>
          )}
        </span>
      </div>
    </div>
  );
}

/** A picture on the whole screen. */
function Viewer({
  file,
  session,
  close,
  fail,
}: {
  file: FileRef;
  session: Session;
  close: () => void;
  fail: (text: string) => void;
}) {
  useBackToClose(close);
  const [url, setUrl] = useState('');
  useEffect(() => {
    let wanted = true;
    session.media.url(file).then(
      (found) => wanted && setUrl(found),
      () => {
        if (!wanted) return;
        fail('La foto non si è potuta scaricare.');
        close();
      },
    );
    return () => {
      wanted = false;
    };
  }, [file.blob]);
  return (
    <div class="viewer fade-in" role="dialog" aria-modal="true" aria-label={file.name}>
      {url && <img src={url} alt={file.name} />}
      <div class="viewer-bar">
        <button type="button" class="icon press" aria-label="Chiudi la foto" onClick={close}>
          <Icon name="close" />
        </button>
        <span>{file.name}</span>
        <button
          type="button"
          class="icon press"
          aria-label="Scarica la foto"
          onClick={() => session.media.save(file).catch(() => fail('La foto non si è potuta scaricare.'))}
        >
          <Icon name="download" />
        </button>
      </div>
    </div>
  );
}

/** Milliseconds before the next trillo may go, given when the last one went. */
function trilloLeft(last: number | null, now: number): number {
  if (last === null) return 0;
  return Math.max(0, Math.min(TRILLO_INTERVAL_MS, last + TRILLO_INTERVAL_MS - now));
}

function secondsLabel(ms: number): string {
  const seconds = Math.ceil(ms / 1000);
  return seconds === 1 ? '1 secondo' : `${seconds} secondi`;
}

/**
 * The trillo bell. After a trillo it recharges for a minute: a magenta ring
 * fills around a quieter bell (a CSS animation, so nothing ticks while it
 * runs) and the bell comes back with a little bounce when it is full.
 */
function NudgeButton({
  last,
  busy,
  count,
  onPress,
}: {
  last: number | null;
  busy: boolean;
  /** The trilli of today in this chat, sent and received: a dot on the bell. */
  count: number;
  onPress: () => void;
}) {
  const [now, setNow] = useState(() => Date.now());
  // The ring is set once per trillo: re-rendering it with a new duration
  // would make the running animation jump.
  const ring = useMemo(() => {
    const left = trilloLeft(last, Date.now());
    return { from: (left / TRILLO_INTERVAL_MS) * 100, duration: left };
  }, [last]);
  const left = Math.min(trilloLeft(last, now), ring.duration);
  // While it recharges, the seconds in the label move once a second.
  useEffect(() => {
    if (left <= 0) return;
    const timer = setTimeout(() => setNow(Date.now()), Math.min(left, 1000));
    return () => clearTimeout(timer);
  }, [now, last, left]);
  const resting = left > 0;
  const label =
    (count === 0 ? 'Trilli di oggi: nessuno' : count === 1 ? 'Trilli di oggi: 1' : `Trilli di oggi: ${count}`) +
    (resting ? `. Il prossimo tra ${secondsLabel(left)}` : '');
  return (
    <button
      type="button"
      class={`icon nudge-button press${resting ? ' resting' : ''}`}
      aria-label={label}
      title={label}
      aria-busy={busy}
      onClick={onPress}
    >
      {resting && (
        <svg class="nudge-ring" viewBox="0 0 44 44" aria-hidden="true">
          <circle class="track" cx="22" cy="22" r="19" pathLength="100" />
          <circle
            key={last}
            class="charge"
            cx="22"
            cy="22"
            r="19"
            pathLength="100"
            style={{ '--from': `${ring.from}`, animationDuration: `${ring.duration}ms` }}
          />
        </svg>
      )}
      <Icon name="bell" size={resting ? 15 : 19} stroke={2.2} />
      {count > 0 && (
        <span key={count} class="nudge-count" aria-hidden="true">
          {count > 99 ? '99+' : count}
        </span>
      )}
    </button>
  );
}

/** Today, as the start of the day: it changes at midnight, and the counter starts again. */
function useToday(): number {
  const startOfToday = () => new Date(new Date().setHours(0, 0, 0, 0)).getTime();
  const [today, setToday] = useState(startOfToday);
  useEffect(() => {
    const midnight = new Date(today).setDate(new Date(today).getDate() + 1);
    // A phone asleep at midnight is caught when it wakes.
    const timer = setTimeout(() => setToday(startOfToday()), Math.max(1000, midnight - Date.now()));
    const wake = () => setToday((was) => (startOfToday() !== was ? startOfToday() : was));
    document.addEventListener('visibilitychange', wake);
    return () => {
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', wake);
    };
  }, [today]);
  return today;
}

/** The trilli of today in a chat, the latest first. */
function todaysTrilli(messages: Message[], today: number): Message[] {
  return messages.filter((m) => m.content.type === 'trillo' && m.at >= today).reverse();
}

/** The sheet of the bell: who sent a trillo today, and the button to send one. */
function TrilliToday({
  trilli,
  me,
  name,
  other,
  last,
  busy,
  send,
}: {
  trilli: Message[];
  me: string | undefined;
  name: (id: string) => string;
  /** The other person of a chat for two; none in a group. */
  other: string | undefined;
  last: number | null;
  busy: boolean;
  send: () => void;
}) {
  const [now, setNow] = useState(() => Date.now());
  const left = trilloLeft(last, now);
  useEffect(() => {
    if (left <= 0) return;
    const timer = setTimeout(() => setNow(Date.now()), Math.min(left, 1000));
    return () => clearTimeout(timer);
  }, [now, left]);
  const mine = trilli.filter((m) => m.sender === me).length;
  const theirs = trilli.length - mine;
  return (
    <div class="trilli">
      <div class="trilli-head">
        <h2>Trilli di oggi</h2>
        <span>si azzera a mezzanotte</span>
      </div>
      <div class="trilli-counts">
        <div class="in">
          <b>{theirs}</b>
          <span>{other ? `da ${other}` : 'ricevuti'}</span>
        </div>
        <div>
          <b>{mine}</b>
          <span>mandati da te</span>
        </div>
      </div>
      {trilli.length === 0 ? (
        <p class="trilli-none">Nessun trillo oggi.</p>
      ) : (
        <ul class="trilli-list">
          {trilli.map((m) => {
            const out = m.sender === me;
            return (
              <li key={m.content.id} class={out ? 'out' : 'in'}>
                <span class="trilli-arrow" aria-hidden="true">
                  <svg viewBox="0 0 24 24" width="14" height="14">
                    <path d={out ? 'M7 17L17 7M9 7h8v8' : 'M17 7L7 17M7 9v8h8'} />
                  </svg>
                </span>
                <span class="trilli-who">
                  {out ? 'Hai mandato un trillo' : `${name(m.sender)} ${other ? 'ti ha' : 'ha'} mandato un trillo`}
                </span>
                <time>{clock(m.at)}</time>
              </li>
            );
          })}
        </ul>
      )}
      <button type="button" class="trilli-send press" disabled={busy || left > 0} onClick={send}>
        <Icon name="bell" size={18} stroke={2.2} />
        {left > 0 ? `Il prossimo tra ${secondsLabel(left)}` : other ? `Manda un trillo a ${other}` : 'Manda un trillo'}
      </button>
    </div>
  );
}

/** A picture the page holds as bytes (a link's preview before it is sent). */
function LocalPicture({ bytes }: { bytes: ArrayBuffer }) {
  const [url, setUrl] = useState('');
  useEffect(() => {
    const made = URL.createObjectURL(new Blob([bytes], { type: 'image/jpeg' }));
    setUrl(made);
    return () => URL.revokeObjectURL(made);
  }, [bytes]);
  return url ? <img src={url} alt="" draggable={false} /> : null;
}

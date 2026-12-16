// What one message looks like: text, a file or a picture, a voice
// message, a sticker, a poll, a meeting.

import { useEffect, useRef, useState } from 'preact/hooks';

import type { FileRef, LinkPreview, Message } from '../engine/protocol';
import { domainOf, findLinks, openable } from '../links';
import { clock } from '../format';
import { documentKind } from '../docs/kind';
import { durationLabel, isPicture, LARGEST_SHOWN, sizeLabel } from '../media';
import type { Session, State } from '../session';
import { Avatar } from '../ui/avatar';
import { useLongPress, useSeen, useSwipeReply } from '../ui/hooks';
import { Icon, PlayIcon, Ticks } from '../ui/icons';
import { EventCard } from './events';
import { callIsLive, callOver } from './calls';

// ---- voice ---------------------------------------------------------------------

/** The voice message that plays, if one does, and how far it is. */
export interface Player {
  id: string | null;
  loading: boolean;
  /** From 0 to 1. */
  progress: number;
  toggle: (id: string, file: FileRef) => void;
}

/** One player for the whole conversation: a second voice stops the first. */
export function usePlayer(session: Session, fail: (text: string) => void): Player {
  const audio = useRef<HTMLAudioElement | null>(null);
  const [id, setId] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [progress, setProgress] = useState(0);
  // The one asked for last: a download that ends late must not start.
  const wanted = useRef<string | null>(null);

  useEffect(() => {
    const element = new Audio();
    audio.current = element;
    const onTime = () => setProgress(element.duration > 0 ? element.currentTime / element.duration : 0);
    const onEnd = () => {
      wanted.current = null;
      setId(null);
      setProgress(0);
    };
    element.addEventListener('timeupdate', onTime);
    element.addEventListener('ended', onEnd);
    return () => {
      element.pause();
      element.removeEventListener('timeupdate', onTime);
      element.removeEventListener('ended', onEnd);
    };
  }, []);

  const toggle = (next: string, file: FileRef) => {
    const element = audio.current;
    if (!element) return;
    element.pause();
    if (wanted.current === next) {
      wanted.current = null;
      setId(null);
      setLoading(false);
      return;
    }
    wanted.current = next;
    setId(next);
    setProgress(0);
    setLoading(true);
    session.media
      .url(file, 'voice')
      .then(async (url) => {
        if (wanted.current !== next) return;
        element.src = url;
        await element.play();
        setLoading(false);
      })
      .catch((error: unknown) => {
        if (wanted.current !== next) return;
        wanted.current = null;
        setId(null);
        setLoading(false);
        // A phone may refuse to play what took a moment to arrive: the
        // message is here now, and the next tap plays it at once.
        if (!(error instanceof DOMException && error.name === 'NotAllowedError')) {
          fail('Il messaggio vocale non si è potuto scaricare: controlla la connessione e riprova.');
        }
      });
  };

  return { id, loading, progress, toggle };
}

function Voice({ message, mine, session, player }: { message: Message; mine: boolean; session: Session; player: Player }) {
  const content = message.content;
  const file = content.file!;
  const box = useRef<HTMLDivElement>(null);
  const seen = useSeen(box);
  // A voice message is small: fetched as soon as it shows, it plays at the tap.
  useEffect(() => {
    if (seen) session.media.url(file, 'voice').catch(() => {});
  }, [seen, file.blob]);

  const playing = player.id === content.id;
  const bars = content.waveform && content.waveform.length > 0 ? content.waveform : Array<number>(24).fill(90);
  const reached = playing ? player.progress * bars.length : 0;
  const duration = durationLabel(content.duration_ms ?? 0);
  return (
    <div class={`voice${mine ? ' on-ink' : ''}`} ref={box}>
      <button
        type="button"
        class={`icon play press${playing && player.loading ? ' waiting' : ''}`}
        aria-label={playing ? 'Ferma il messaggio vocale' : `Ascolta il messaggio vocale, ${duration}`}
        onClick={() => player.toggle(content.id, file)}
      >
        <PlayIcon playing={playing} />
      </button>
      <span class="wave" aria-hidden="true">
        {bars.map((bar, i) => (
          <span key={i} class={i < reached ? 'done' : ''} style={{ height: `${4 + Math.round((bar / 255) * 22)}px` }} />
        ))}
      </span>
      <span class="voice-time">{duration}</span>
    </div>
  );
}

// ---- files, pictures, stickers ---------------------------------------------------

function Picture({
  file,
  session,
  sticker,
  label,
  view,
}: {
  file: FileRef;
  session: Session;
  sticker?: boolean;
  label: string;
  view?: (file: FileRef) => void;
}) {
  const box = useRef<HTMLSpanElement>(null);
  const seen = useSeen(box);
  const [url, setUrl] = useState('');
  const [failed, setFailed] = useState(false);
  const [asked, setAsked] = useState(file.size <= LARGEST_SHOWN);
  const [tries, setTries] = useState(0);

  useEffect(() => {
    if (!seen || !asked || url) return;
    let wanted = true;
    setFailed(false);
    session.media.url(file).then(
      (found) => wanted && setUrl(found),
      () => wanted && setFailed(true),
    );
    return () => {
      wanted = false;
    };
  }, [seen, asked, tries, file.blob]);

  if (url) {
    const picture = <img src={url} alt={label} draggable={false} onError={() => setFailed(true)} />;
    if (failed) return <span class="picture-wait">Immagine non leggibile</span>;
    return sticker ? (
      <span class="sticker">{picture}</span>
    ) : (
      <button type="button" class="picture press" aria-label={`Apri ${label}`} onClick={() => view?.(file)}>
        {picture}
      </button>
    );
  }
  return (
    <span class={sticker ? 'sticker waiting' : 'picture-wait'} ref={box}>
      {failed ? (
        <button type="button" class="again press" onClick={() => setTries((n) => n + 1)}>
          <Icon name="retry" size={13} stroke={2.2} />
          Non scaricata: riprova
        </button>
      ) : !asked ? (
        <button type="button" class="again calm press" onClick={() => setAsked(true)}>
          <Icon name="download" size={13} stroke={2.2} />
          Mostra la foto · {sizeLabel(file.size)}
        </button>
      ) : (
        !sticker && <span class="pulse" aria-label="Scarico la foto" />
      )}
    </span>
  );
}

function FileCard({
  file,
  session,
  view,
  fail,
}: {
  file: FileRef;
  session: Session;
  view: (file: FileRef) => void;
  fail: (text: string) => void;
}) {
  // The arrow downloads without opening: 'busy' while it comes, 'done' after.
  const [state, setState] = useState<'idle' | 'busy' | 'done'>('idle');
  // A PDF or a text file opens in the reader; anything else is saved.
  const readable = documentKind(file) !== 'other';
  const download = async () => {
    if (state === 'busy') return;
    setState('busy');
    try {
      await session.media.save(file);
      setState('done');
    } catch {
      setState('idle');
      fail(`«${file.name}» non si è potuto scaricare: controlla la connessione e riprova.`);
    }
  };
  const meta = state === 'busy' ? 'Scarico…' : state === 'done' ? `Scaricato · ${sizeLabel(file.size)}` : `${sizeLabel(file.size)} · cifrato`;
  return (
    <div class="attachment-row">
      <button
        type="button"
        class="attachment press"
        aria-label={readable ? `Apri ${file.name}` : `Scarica ${file.name}`}
        onClick={() => (readable ? view(file) : void download())}
      >
        <span class="tile">
          <Icon name="file" size={18} />
        </span>
        <span class="two-lines">
          <b>{file.name}</b>
          <span>{meta}</span>
        </span>
      </button>
      <button
        type="button"
        class={`attachment-save press${state === 'busy' ? ' busy' : state === 'done' ? ' done' : ''}`}
        aria-label={state === 'done' ? `${file.name} scaricato: scaricalo di nuovo` : `Scarica ${file.name} senza aprirlo`}
        onClick={() => void download()}
      >
        {state === 'busy' ? <span class="ring" aria-hidden="true" /> : <Icon name={state === 'done' ? 'check' : 'download'} size={17} />}
      </button>
    </div>
  );
}

// ---- polls ------------------------------------------------------------------------

/** A poll: pills to pick from. The results fill in only once I have voted, so
 * nobody follows the crowd; a vote can still be changed or taken back. */
function Poll({
  message,
  mine,
  session,
  state,
  fail,
}: {
  message: Message;
  mine: boolean;
  session: Session;
  state: State;
  fail: (text: string) => void;
}) {
  const content = message.content;
  const options = content.options ?? [];
  const tally = message.tally ?? { counts: [], voters: 0, mine: [], who: [] };
  const [sending, setSending] = useState(false);
  const me = state.account?.user_id;

  const pick = async (option: number) => {
    if (sending) return;
    const had = tally.mine.includes(option);
    const choices = content.multiple
      ? had
        ? tally.mine.filter((chosen) => chosen !== option)
        : [...tally.mine, option].sort((a, b) => a - b)
      : had
        ? []
        : [option];
    setSending(true);
    try {
      await session.vote(content.id, choices);
    } catch {
      fail('Il voto non è partito: controlla la connessione e riprova.');
    } finally {
      setSending(false);
    }
  };

  const revealed = tally.mine.length > 0;
  const lead = Math.max(0, ...tally.counts);
  const voters = tally.voters === 1 ? '1 persona ha votato' : `${tally.voters} persone hanno votato`;
  const nameOf = (id: string) => (id === me ? 'Tu' : (state.users.find((user) => user.id === id)?.name ?? '?'));
  return (
    <div class={`poll${revealed ? ' revealed' : ''}${mine ? ' own' : ''}`}>
      <span class="poll-kind">
        <Icon name="poll" size={12} stroke={2.4} />
        {content.multiple ? 'Sondaggio · più risposte' : 'Sondaggio · una risposta'}
      </span>
      <b class="poll-question">{content.question}</b>
      <div class="poll-options" role="group" aria-label="Risposte">
        {options.map((option, i) => {
          const count = tally.counts[i] ?? 0;
          const chosen = tally.mine.includes(i);
          const share = tally.voters > 0 ? Math.round((count / tally.voters) * 100) : 0;
          const leader = revealed && lead > 0 && count === lead && !chosen;
          return (
            <button
              key={i}
              type="button"
              class={`poll-option press${chosen ? ' mine' : ''}`}
              aria-pressed={chosen}
              aria-label={revealed ? `${option}, ${count === 1 ? '1 voto' : `${count} voti`}` : option}
              disabled={sending}
              onClick={() => void pick(i)}
            >
              <span class="poll-fill" style={{ width: revealed ? `${share}%` : '0%' }} aria-hidden="true" />
              <span class="poll-text">{option}</span>
              {leader && <span class="poll-lead">in testa</span>}
              {chosen && (
                <span class="poll-check" aria-hidden="true">
                  <Icon name="check" size={12} stroke={3} />
                </span>
              )}
              {revealed && (
                <span class="poll-count" aria-hidden="true">
                  {share}%
                </span>
              )}
            </button>
          );
        })}
      </div>
      <span class="poll-foot">
        {revealed && tally.who.length > 0 && (
          <span class="poll-faces" aria-hidden="true">
            {tally.who.slice(0, 6).map((id) => (
              <Avatar key={id} id={id} name={nameOf(id)} size="tiny" />
            ))}
          </span>
        )}
        <span class="elsewhere">{revealed ? `${voters} · tocca per cambiare` : 'Vota per vedere i risultati'}</span>
      </span>
    </div>
  );
}

// ---- the bubble ---------------------------------------------------------------------

export interface BubbleItem {
  message: Message;
  mine: boolean;
  first: boolean;
  last: boolean;
}

/** The message a reply answers, in one line. */
function Quote({ target, messages, state }: { target: string; messages: Message[]; state: State }) {
  const found = messages.find((message) => message.content.id === target);
  if (!found) return <span class="quote">Messaggio precedente</span>;
  const me = state.account?.user_id;
  const who = found.sender === me ? 'Tu' : (state.users.find((user) => user.id === found.sender)?.name ?? 'Qualcuno');
  return (
    <span class="quote">
      <b>{who}</b>
      <span>{found.deleted ? 'Messaggio eliminato' : found.preview}</span>
    </span>
  );
}

/** A text with its links clickable; they open in the browser. */
export function Linked({ text }: { text: string }) {
  const found = findLinks(text);
  if (found.length === 0) return <>{text}</>;
  const parts = [];
  let at = 0;
  for (const link of found) {
    if (link.start > at) parts.push(text.slice(at, link.start));
    parts.push(
      <a
        key={link.start}
        class="link"
        href={link.url}
        target="_blank"
        rel="noopener noreferrer"
        // A tap on a link opens it; it does not open the message's actions.
        onPointerDown={(e) => e.stopPropagation()}
      >
        {text.slice(link.start, link.end)}
      </a>,
    );
    at = link.end;
  }
  if (at < text.length) parts.push(text.slice(at));
  return <>{parts}</>;
}

/**
 * The preview of a text's link, hooked under the bubble as its own glass
 * tile (board "Anteprima dei link", option C): the picture with the title
 * over it, or the title and two lines without one; the site and "Apri".
 */
function LinkTile({ link, session }: { link: LinkPreview; session: Session }) {
  const box = useRef<HTMLAnchorElement>(null);
  const seen = useSeen(box);
  const [picture, setPicture] = useState('');
  useEffect(() => {
    if (!seen || !link.image || picture) return;
    let wanted = true;
    session.media.url(link.image).then(
      (found) => wanted && setPicture(found),
      () => {},
    );
    return () => {
      wanted = false;
    };
  }, [seen, link.image?.blob]);
  if (!openable(link.url)) return null;
  const domain = domainOf(link.url);
  return (
    <a
      ref={box}
      class="link-tile press"
      href={link.url}
      target="_blank"
      rel="noopener noreferrer"
      aria-label={`Apri ${link.title}, ${link.site || domain}`}
      onPointerDown={(e) => e.stopPropagation()}
    >
      {link.image ? (
        <span class="link-picture" aria-hidden="true">
          {picture && <img src={picture} alt="" draggable={false} />}
          <b>{link.title}</b>
        </span>
      ) : (
        <span class="link-words">
          <b>{link.title}</b>
          {link.description && <span>{link.description}</span>}
        </span>
      )}
      <span class="link-foot">
        <span class="link-letter" aria-hidden="true">
          {domain.slice(0, 1).toUpperCase()}
        </span>
        <span class="link-site">{link.site || domain}</span>
        <span class="link-open" aria-hidden="true">
          Apri
          <Icon name="open" size={14} stroke={2.2} />
        </span>
      </span>
    </a>
  );
}

/** Re-renders every `ms`, for what changes with time alone. */
function useNow(ms: number): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(timer);
  }, [ms]);
  return now;
}

/**
 * A call told in the chat: a button to join while somebody is in it, then
 * how it went ("Chiamata vocale · 12 min"), with nothing to join any more.
 */
function CallBody({
  message,
  group,
  state,
  call,
}: {
  message: Message;
  group: boolean;
  state: State;
  call?: (video: boolean, id: string) => void;
}) {
  const now = useNow(20_000);
  const content = message.content;
  const video = content.video === true;
  const record = state.calls?.find((c) => c.id === content.id);
  if (callIsLive(record, message.at, now)) {
    return (
      <>
        <span class="text">{message.preview}</span>
        {call && (
          <button
            type="button"
            class="join press"
            aria-label={video ? 'Entra nella videochiamata' : 'Entra nella chiamata'}
            onClick={() => call(video, content.id)}
          >
            <Icon name={video ? 'video' : 'call'} size={15} stroke={2.2} />
            Entra
          </button>
        )}
      </>
    );
  }
  const over = callOver(record, video, group);
  return (
    <span class={over.missed ? 'call-over missed' : 'call-over'}>
      <span class="call-over-icon" aria-hidden="true">
        <Icon name={over.missed ? 'missed' : video ? 'video' : 'call'} size={18} stroke={2} />
      </span>
      <span class="two-lines">
        <b>{over.title}</b>
        <span>{over.sub}</span>
      </span>
    </span>
  );
}

export function Bubble({
  item,
  group,
  others,
  sender,
  session,
  state,
  messages,
  player,
  act,
  reply,
  view,
  call,
  fail,
}: {
  item: BubbleItem;
  group: boolean;
  /** How many people could read a message of mine. */
  others: number;
  sender: string;
  session: Session;
  state: State;
  /** The messages on screen, to find the one a reply answers. */
  messages: Message[];
  player: Player;
  /** Opens what can be done with a message. */
  act: (message: Message) => void;
  /** Answers the message, dragged to the left; absent where I cannot. */
  reply?: (message: Message) => void;
  /** Opens a picture on the whole screen. */
  view: (file: FileRef) => void;
  /** Enters the call a message tells of; absent where I cannot. */
  call?: (video: boolean, id: string) => void;
  fail: (text: string) => void;
}) {
  const { message, mine, first, last } = item;
  const content = message.content;
  const me = state.account?.user_id;
  const read = message.read_by > 0;
  const readByAll = group ? message.read_by >= others : read;
  const press = useLongPress(() => act(message));
  const swipe = useSwipeReply(reply && !message.deleted ? () => reply(message) : undefined);
  const sticker = content.type === 'sticker' && !message.deleted && content.file !== undefined;

  let body;
  if (message.deleted) body = <i class="gone">Messaggio eliminato</i>;
  else if (content.type === 'text') {
    body = (
      <>
        {content.reply_to && <Quote target={content.reply_to} messages={messages} state={state} />}
        <span class="text">
          <Linked text={content.text ?? ''} />
        </span>
      </>
    );
  } else if (content.type === 'file' && content.file) {
    body = (
      <>
        {isPicture(content.file) ? (
          <Picture file={content.file} session={session} label={content.file.name} view={view} />
        ) : (
          <FileCard file={content.file} session={session} view={view} fail={fail} />
        )}
        {content.caption && <span class="text">{content.caption}</span>}
      </>
    );
  } else if (content.type === 'voice' && content.file) {
    body = <Voice message={message} mine={mine} session={session} player={player} />;
  } else if (sticker) {
    body = <Picture file={content.file!} session={session} sticker label={content.label || 'Adesivo'} />;
  } else if (content.type === 'poll') {
    body = <Poll message={message} mine={mine} session={session} state={state} fail={fail} />;
  } else if (content.type === 'event' && message.event) {
    body = <EventCard event={message.event} session={session} me={me} fail={fail} />;
  } else if (content.type === 'call') {
    body = <CallBody message={message} group={group} state={state} call={call} />;
  } else {
    body = (
      <>
        <span class="text">{message.preview}</span>
      </>
    );
  }

  const forwarded = !message.deleted && typeof content.forwarded_from === 'string' ? content.forwarded_from : '';
  return (
    <div class={`turn msg${mine ? ' mine' : ''}${first ? ' lead' : ''}${last ? ' last' : ''}`} {...swipe}>
      {reply && !message.deleted && (
        <span class="swipe-reply" data-stay aria-hidden="true">
          <Icon name="reply" size={17} stroke={2.2} />
        </span>
      )}
      {group && !mine && (last ? <Avatar id={message.sender} name={sender} size="tiny" /> : <span class="avatar-gap" />)}
      <div class="turn-body">
        {group && !mine && first && <span class="author">{sender}</span>}
        <div
          class={sticker ? 'bubble bare' : 'bubble'}
          data-kind={message.deleted ? 'gone' : content.type}
          // What can be done with it opens with a long press, or with Enter.
          tabIndex={message.deleted ? undefined : 0}
          aria-haspopup={message.deleted ? undefined : 'dialog'}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && e.target === e.currentTarget && !message.deleted) act(message);
          }}
          {...(message.deleted ? {} : press)}
        >
          {forwarded && (
            <span class="forwarded">
              <Icon name="forward" size={13} stroke={2.2} />
              Inoltrato da {forwarded}
            </span>
          )}
          {body}
        </div>
        {content.type === 'text' && content.link && !message.deleted && (
          <LinkTile link={content.link} session={session} />
        )}
        {message.reactions.length > 0 && !message.deleted && (
          <div class="reactions">
            {message.reactions.map((reaction) => {
              const own = me !== undefined && reaction.users.includes(me);
              return (
                <button
                  key={reaction.emoji}
                  type="button"
                  class={`reaction press${own ? ' own' : ''}`}
                  aria-pressed={own}
                  aria-label={`${reaction.emoji}, ${reaction.users.length}`}
                  onClick={() =>
                    session.react(content.id, reaction.emoji).catch(() => fail('La reazione non è partita: riprova.'))
                  }
                >
                  <span>{reaction.emoji}</span>
                  {reaction.users.length}
                </button>
              );
            })}
          </div>
        )}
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

// A call: who is in it, the microphone and the camera, the way out. And
// around it, what a call leaves on the other screens: the strip that
// brings back a call put away, and the card of a call that is ringing.

import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';

import type { Person, Picture, Source } from '../call/types';
import { durationLabel } from '../media';
import type { CallState, Incoming, Session, State } from '../session';
import { Avatar } from '../ui/avatar';
import { useBackToClose } from '../ui/hooks';
import { Icon } from '../ui/icons';

/** Now, read again every second. */
function useNow(): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

function chatTitle(state: State, chat: string): string {
  return state.chats.find((c) => c.id === chat)?.title ?? 'Chiamata';
}

function firstName(name: string): string {
  return name.split(/\s+/u)[0] ?? name;
}

/** What one tile shows: somebody's camera (or initials), or a shared screen. */
interface Shown {
  person: Person;
  source: Source;
}

const keyOf = (shown: Shown) => `${shown.person.id}/${shown.source}`;

function Tile({
  session,
  shown,
  big,
  mirrored,
  pick,
}: {
  session: Session;
  shown: Shown;
  big: boolean;
  /** My own front camera looks like a mirror, as on every phone. */
  mirrored: boolean;
  pick?: () => void;
}) {
  const { person, source } = shown;
  const track = source === 'screen' ? person.screen : person.camera;
  const video = useRef<HTMLVideoElement>(null);
  useEffect(() => {
    if (!track || !video.current) return;
    return session.callShow(person.id, source, video.current);
  }, [session, person.id, source, track]);

  const name = person.me ? 'Tu' : big ? person.name : firstName(person.name);
  const label = source === 'screen' ? `Schermo di ${person.me ? 'questo telefono' : person.name}` : name;
  const inside = (
    <>
      {track ? (
        <video
          ref={video}
          class={`${source === 'screen' ? 'contain' : ''}${mirrored ? ' mirror' : ''}`}
          autoplay
          playsInline
          muted
        />
      ) : (
        <Avatar id={person.user} name={person.name} size={big ? 'big' : 'row'} />
      )}
      <span class="tile-name">
        {person.speaking && source === 'camera' && (
          <span class="eq" aria-hidden="true">
            <span />
            <span />
            <span />
          </span>
        )}
        {!person.mic && source === 'camera' && (
          <span class="tile-muted">
            <Icon name="mic_off" size={big ? 14 : 12} stroke={2.3} />
          </span>
        )}
        <span>{source === 'screen' ? `Schermo · ${name}` : name}</span>
      </span>
    </>
  );
  const state = `${label}${person.mic || source === 'screen' ? '' : ', microfono chiuso'}${person.speaking ? ', sta parlando' : ''}`;
  if (pick) {
    return (
      <button
        type="button"
        class={`call-tile press${person.speaking ? ' speaking' : ''}`}
        aria-label={`${state}. Metti in evidenza`}
        onClick={pick}
      >
        {inside}
      </button>
    );
  }
  return (
    <div class={`call-tile main${person.speaking ? ' speaking' : ''}`} role="img" aria-label={state}>
      {inside}
    </div>
  );
}

/** Everything that could fill a tile, the others first. */
function tiles(picture: Picture): Shown[] {
  const all: Shown[] = [];
  for (const person of picture.people) {
    if (person.screen && !person.me) all.push({ person, source: 'screen' });
  }
  for (const person of picture.people) all.push({ person, source: 'camera' });
  return all;
}

function Stage({ session, picture }: { session: Session; picture: Picture }) {
  const all = tiles(picture);
  const [pinned, setPinned] = useState<string | null>(null);
  // Who spoke last stays in front until somebody else speaks.
  const lastSpoke = useRef<string | null>(null);
  const speaking = picture.people.find((p) => p.speaking && !p.me);
  if (speaking) lastSpoke.current = speaking.id;

  const main =
    all.find((t) => keyOf(t) === pinned) ??
    all.find((t) => t.source === 'screen') ??
    all.find((t) => !t.person.me && t.person.id === lastSpoke.current) ??
    all.find((t) => !t.person.me) ??
    all[0];
  if (!main) return <div class="call-stage" />;
  const rest = all.filter((t) => t !== main);
  const alone = picture.people.length === 1;
  const mirror = (t: Shown) => t.person.me && t.source === 'camera' && picture.facing === 'user';

  return (
    <div class="call-stage">
      <Tile key={keyOf(main)} session={session} shown={main} big mirrored={mirror(main)} />
      {alone && <p class="call-alone">Per ora ci sei solo tu: gli altri entrano dalla chat.</p>}
      {rest.length > 0 && (
        <div class="call-thumbs" aria-label="Gli altri nella chiamata">
          {rest.map((t) => (
            <Tile
              key={keyOf(t)}
              session={session}
              shown={t}
              big={false}
              mirrored={mirror(t)}
              pick={() => setPinned(keyOf(t))}
            />
          ))}
        </div>
      )}
    </div>
  );
}

/** The call on the whole screen. */
function CallScreen({ session, state, call }: { session: Session; state: State; call: CallState }) {
  // The phone's "back" puts the call away; it does not end it. What is
  // left on screen of a call that is over just closes.
  useBackToClose(() => (session.inCall ? session.showCall(false) : void session.leaveCall()));
  const screen = useRef<HTMLElement>(null);
  // Who moves with a keyboard, or listens, starts from the call.
  useEffect(() => screen.current?.focus({ preventScroll: true }), []);
  const now = useNow();
  const title = chatTitle(state, call.chat);
  const picture = call.picture;
  const on = call.phase === 'live' && picture !== null;
  const others = picture ? new Set(picture.people.filter((p) => !p.me).map((p) => p.user)).size : 0;

  let sub: string;
  if (call.phase === 'opening') sub = 'Entro nella chiamata…';
  else if (!on) sub = 'Chiamata chiusa';
  else if (picture.state === 'reconnecting') sub = 'Riconnessione…';
  else sub = durationLabel(Math.max(0, now - picture.since));

  return (
    <section class="app call" aria-label={`Chiamata: ${title}`} tabIndex={-1} ref={screen}>
      <header class="glass bar">
        {on ? (
          <button
            type="button"
            class="icon press"
            aria-label="Riduci la chiamata e torna alle chat"
            onClick={() => history.back()}
          >
            <Icon name="down" />
          </button>
        ) : (
          <span class="bar-gap" />
        )}
        <div class="bar-text">
          <h1>{title}</h1>
          <p class="call-sub">
            {on && picture.encrypted && <Icon name="lock" size={12} stroke={2.4} />}
            <span class="digits">{sub}</span>
            {on && <span>{picture.encrypted ? '· cifrata end-to-end' : '· cifratura da controllare'}</span>}
          </p>
        </div>
        {on && (
          <span class="call-count" role="img" aria-label={others === 0 ? 'Nessun altro nella chiamata' : `Con te: ${others}`}>
            <Icon name="people" size={18} />
            {others + 1}
          </span>
        )}
      </header>

      {on ? (
        <Stage session={session} picture={picture} />
      ) : (
        <div class="call-stage">
          <div class="call-tile main waiting">
            <Avatar id={call.chat} name={title} size="big" />
            <p role={call.phase === 'opening' ? 'status' : 'alert'}>
              {call.phase === 'opening' ? 'Entro nella chiamata…' : (call.message ?? 'La chiamata è finita.')}
            </p>
          </div>
        </div>
      )}

      {on && picture.silent && (
        <button type="button" class="call-note press" onClick={() => session.callUnmute()}>
          <Icon name="sound" size={17} />
          Tocca per sentire gli altri
        </button>
      )}
      {on && picture.problem && (
        <p class="call-note warn" role="alert">
          {picture.problem}
        </p>
      )}

      {on ? (
        <div class="glass call-bar" role="toolbar" aria-label="Comandi della chiamata">
          <button
            type="button"
            class={`icon press${picture.mic ? ' soft' : ' off'}`}
            aria-label={picture.mic ? 'Chiudi il microfono' : 'Apri il microfono'}
            aria-pressed={picture.mic}
            onClick={() => session.callMic(!picture.mic)}
          >
            <Icon name={picture.mic ? 'mic' : 'mic_off'} size={21} />
          </button>
          <button
            type="button"
            class={`icon press${picture.camera ? ' soft' : ' off'}`}
            aria-label={picture.camera ? 'Spegni la fotocamera' : 'Accendi la fotocamera'}
            aria-pressed={picture.camera}
            onClick={() => session.callCamera(!picture.camera)}
          >
            <Icon name={picture.camera ? 'video' : 'video_off'} size={21} />
          </button>
          {picture.camera && (
            <button
              type="button"
              class="icon soft press pop"
              aria-label={picture.facing === 'user' ? 'Passa alla fotocamera dietro' : 'Passa alla fotocamera davanti'}
              onClick={() => session.callFlip()}
            >
              <Icon name="flip" size={20} />
            </button>
          )}
          <button
            type="button"
            class="icon leave press"
            aria-label="Esci dalla chiamata"
            onClick={() => void session.leaveCall()}
          >
            <Icon name="hangup" size={22} />
          </button>
        </div>
      ) : call.phase === 'opening' ? (
        <div class="glass call-bar" role="toolbar" aria-label="Comandi della chiamata">
          <button type="button" class="icon leave press" aria-label="Annulla" onClick={() => void session.leaveCall()}>
            <Icon name="hangup" size={22} />
          </button>
        </div>
      ) : (
        <div class="call-ends">
          <button type="button" class="wide soft press" onClick={() => void session.leaveCall()}>
            Chiudi
          </button>
          <button
            type="button"
            class="wide primary press"
            onClick={() => void session.enterCall(call.chat, call.video, false).catch(() => {})}
          >
            {call.phase === 'failed' ? 'Riprova' : 'Rientra'}
          </button>
        </div>
      )}
    </section>
  );
}

/** The strip that brings back a call put away. */
function CallStrip({ session, state, call }: { session: Session; state: State; call: CallState }) {
  const now = useNow();
  const since = call.picture?.since;
  return (
    <button
      type="button"
      class="call-strip press pop"
      aria-label={`Chiamata in corso: ${chatTitle(state, call.chat)}. Torna alla chiamata`}
      onClick={() => session.showCall(true)}
    >
      <span class="live-dot" aria-hidden="true" />
      <span class="call-strip-title">{chatTitle(state, call.chat)}</span>
      <span class="digits">{since ? durationLabel(Math.max(0, now - since)) : '…'}</span>
      <span class="call-strip-go">Torna</span>
    </button>
  );
}

/** A call that somebody just started. */
function Ringing({ session, state, incoming }: { session: Session; state: State; incoming: Incoming }) {
  const [failure, setFailure] = useState('');
  const chat = state.chats.find((c) => c.id === incoming.chat);
  const caller = session.user(incoming.from)?.name ?? 'Qualcuno';
  const what = incoming.video ? 'una videochiamata' : 'una chiamata';
  const text =
    chat && chat.kind !== 'direct'
      ? `${firstName(caller)} ha avviato ${what} in ${chat.title}`
      : incoming.video
        ? 'Ti sta videochiamando'
        : 'Ti sta chiamando';
  return (
    <div class="call-ring glass rise" role="alertdialog" aria-label={`${caller}: ${text}`}>
      <Avatar id={incoming.from} name={caller} size="row" />
      <div class="call-ring-text">
        <strong>{caller}</strong>
        <span>{failure || text}</span>
      </div>
      <button type="button" class="icon soft press" aria-label="Non ora" onClick={() => session.stopRinging()}>
        <Icon name="close" size={19} />
      </button>
      <button
        type="button"
        class="icon answer press"
        aria-label={incoming.video ? 'Rispondi con il video' : 'Rispondi'}
        onClick={() => session.enterCall(incoming.chat, incoming.video, false, incoming.id).catch((e: Error) => setFailure(e.message))}
      >
        <Icon name={incoming.video ? 'video' : 'call'} size={20} />
      </button>
    </div>
  );
}

/**
 * What calls put over whichever screen is showing: the call itself, or
 * the strip of one put away, or a call that rings.
 */
export function Calls({ session, state }: { session: Session; state: State }) {
  const call = state.call;
  // Only a call that is on can be put away: one that failed or ended says so in full.
  const strip = call !== null && call.small && session.inCall;
  // The screens leave room at the top for the strip.
  useLayoutEffect(() => {
    document.documentElement.classList.toggle('con-chiamata', strip);
    return () => document.documentElement.classList.remove('con-chiamata');
  }, [strip]);

  return (
    <>
      {call && !strip && <CallScreen session={session} state={state} call={call} />}
      {call && strip && <CallStrip session={session} state={state} call={call} />}
      {state.incoming && !session.inCall && (
        <Ringing key={state.incoming.n} session={session} state={state} incoming={state.incoming} />
      )}
    </>
  );
}

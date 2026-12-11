// Before there is an account on this phone: the engine starting, the link
// with a computer (after its QR code), or a new person with the team code.

import { useEffect, useRef, useState } from 'preact/hooks';

import type { StartFailure } from '../engine/protocol';
import { words, type Session } from '../session';
import { Logo } from '../ui/icons';

/** How this device is called in the list of devices. */
function deviceName(): string {
  const agent = navigator.userAgent;
  if (/iPhone/.test(agent)) return 'iPhone';
  if (/iPad/.test(agent)) return 'iPad';
  if (/Android/.test(agent)) return 'Telefono Android';
  return 'Browser';
}

export function Starting() {
  return (
    <main class="app center" aria-busy="true">
      <span class="splash">
        <Logo size={72} />
      </span>
      <p class="sr" role="status">
        Avvio di Trillo…
      </p>
    </main>
  );
}

const BROKEN: Record<StartFailure, { title: string; text: string }> = {
  busy: {
    title: 'Trillo è già aperto',
    text: 'È aperto in un\'altra scheda di questo browser. Usa quella, oppure chiudila e ricarica questa pagina.',
  },
  wasm: {
    title: 'Trillo non si è avviato',
    text: 'Il motore di Trillo non è stato caricato. Controlla la connessione e ricarica la pagina.',
  },
  storage: {
    title: 'Manca lo spazio per le chat',
    text: 'Questo browser non lascia a Trillo lo spazio privato in cui tenere le chat. Succede in navigazione privata: apri la pagina in una scheda normale.',
  },
};

export function Broken({ broken }: { broken: { failure?: StartFailure; message: string } }) {
  const known = broken.failure ? BROKEN[broken.failure] : undefined;
  return (
    <main class="app center">
      <section class="card first pop" role="alert">
        <Logo size={56} />
        <h1>{known?.title ?? 'Trillo non si è avviato'}</h1>
        <p>{known?.text ?? 'Qualcosa non ha funzionato. Ricarica la pagina.'}</p>
        <p class="fine">{broken.message}</p>
        <button type="button" class="wide primary press" onClick={() => location.reload()}>
          Ricarica
        </button>
        <a class="wide quiet press" href="/?verifica">
          Verifica questo telefono
        </a>
      </section>
    </main>
  );
}

type Step =
  | { name: 'intro'; note?: string }
  | { name: 'form' }
  | { name: 'linking' }
  | { name: 'code'; digits: string }
  | { name: 'refused' };

export function Welcome({ session, linkCode }: { session: Session; linkCode: string | null }) {
  const [step, setStep] = useState<Step>(linkCode ? { name: 'linking' } : { name: 'intro' });

  // With a code from the computer's QR, the link starts by itself.
  useEffect(() => {
    if (!linkCode) return;
    session.linkBegin(linkCode, deviceName()).then(
      (digits) => setStep({ name: 'code', digits }),
      (error: unknown) =>
        setStep({
          name: 'intro',
          note: `Il codice inquadrato non vale più (${words(error)}). Sul computer apri di nuovo «Collega un telefono» e inquadra il codice nuovo.`,
        }),
    );
  }, [linkCode, session]);

  // Then the phone waits for the computer's answer.
  const waiting = step.name === 'code';
  useEffect(() => {
    if (!waiting) return;
    let over = false;
    let timer: ReturnType<typeof setTimeout>;
    const ask = async () => {
      try {
        const answer = await session.linkCollect();
        if (over) return;
        if (answer === 'refused') {
          setStep({ name: 'refused' });
          return;
        }
        if (answer === 'linked') return;
      } catch {
        // No line just now: the next round asks again.
      }
      if (!over) timer = setTimeout(ask, 1500);
    };
    timer = setTimeout(ask, 800);
    return () => {
      over = true;
      clearTimeout(timer);
    };
  }, [waiting, session]);

  return (
    <main class="app center">
      {step.name === 'intro' && (
        <section class="card first pop">
          <Logo size={56} />
          <h1>Trillo sul telefono</h1>
          <p>
            Per avere qui le tue chat, apri Trillo sul computer, vai in Impostazioni, scegli «Collega un telefono» e
            inquadra il codice con la fotocamera.
          </p>
          {step.note && (
            <p class="warning" role="alert">
              {step.note}
            </p>
          )}
          <button type="button" class="wide soft press" onClick={() => setStep({ name: 'form' })}>
            Entra con il codice del team
          </button>
          <a class="wide quiet press" href="/?verifica">
            Verifica questo telefono
          </a>
        </section>
      )}
      {step.name === 'form' && <SignUp session={session} back={() => setStep({ name: 'intro' })} />}
      {step.name === 'linking' && (
        <section class="card first pop" aria-busy="true">
          <Logo size={56} />
          <h1>Collego questo telefono…</h1>
          <p>Un momento: preparo le chiavi di cifratura di questo telefono.</p>
        </section>
      )}
      {step.name === 'code' && (
        <section class="card first pop">
          <Logo size={56} />
          <h1>Controlla il codice</h1>
          <p>Sul computer è comparso un codice di sicurezza. Se è uguale a questo, conferma dal computer.</p>
          <p class="digits" aria-label={`Codice di sicurezza ${step.digits}`}>
            {step.digits}
          </p>
          <p class="waiting" role="status">
            <span class="pulse" aria-hidden="true" />
            Aspetto la conferma sul computer…
          </p>
          <button
            type="button"
            class="wide quiet press"
            onClick={() =>
              setStep({
                name: 'intro',
                note: 'Collegamento annullato. Sul computer scegli «Rifiuta», poi riprova con un codice nuovo.',
              })
            }
          >
            Il codice è diverso: annulla
          </button>
        </section>
      )}
      {step.name === 'refused' && (
        <section class="card first pop">
          <Logo size={56} />
          <h1>Collegamento rifiutato</h1>
          <p>Dal computer la richiesta è stata rifiutata, e questo telefono non è stato collegato.</p>
          <button type="button" class="wide soft press" onClick={() => setStep({ name: 'intro' })}>
            Ho capito
          </button>
        </section>
      )}
    </main>
  );
}

function SignUp({ session, back }: { session: Session; back: () => void }) {
  const [name, setName] = useState('');
  const [secret, setSecret] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const first = useRef<HTMLInputElement>(null);
  useEffect(() => first.current?.focus(), []);

  const ready = name.trim().length > 0 && secret.trim().length > 0 && !busy;
  const submit = async (e: Event) => {
    e.preventDefault();
    if (!ready) return;
    setBusy(true);
    setError('');
    try {
      await session.register(name.trim(), secret.trim(), deviceName());
    } catch (failure) {
      setError(words(failure));
      setBusy(false);
    }
  };

  return (
    <form class="card first pop" onSubmit={submit} aria-busy={busy}>
      <Logo size={56} />
      <h1>Entra nel team</h1>
      <p>
        Così questo telefono diventa una persona nuova del team, con chat sue. Per avere qui le chat che hai sul
        computer serve invece il codice QR.
      </p>
      <label class="field">
        <span>Il tuo nome</span>
        <input
          ref={first}
          value={name}
          onInput={(e) => setName(e.currentTarget.value)}
          autocomplete="name"
          autocapitalize="words"
          enterkeyhint="next"
          maxLength={60}
        />
      </label>
      <label class="field">
        <span>Codice del team</span>
        <input
          type="password"
          value={secret}
          onInput={(e) => setSecret(e.currentTarget.value)}
          autocomplete="off"
          autocapitalize="none"
          spellcheck={false}
          enterkeyhint="go"
        />
      </label>
      {error && (
        <p class="warning" role="alert">
          {error}
        </p>
      )}
      <button type="submit" class="wide primary press" disabled={!ready}>
        {busy ? 'Un momento…' : 'Entra'}
      </button>
      <button type="button" class="wide quiet press" onClick={back} disabled={busy}>
        Indietro
      </button>
    </form>
  );
}

/** How long the computer may take before the phone offers to go on alone. */
const PATIENCE_MS = 20_000;

/**
 * Just linked: the computer sends over the chats so far, sealed with a key
 * from the QR code, and only then does the app open.
 */
export function Arriving({ session }: { session: Session }) {
  const [came, setCame] = useState<{ chats: number; messages: number } | null>(null);
  const [late, setLate] = useState(false);
  const [trouble, setTrouble] = useState('');
  const [leaving, setLeaving] = useState(false);

  useEffect(() => {
    if (came) return;
    let over = false;
    let timer: ReturnType<typeof setTimeout>;
    const patience = setTimeout(() => setLate(true), PATIENCE_MS);
    const ask = async () => {
      try {
        const taken = await session.historyTake();
        if (over) return;
        if (taken) {
          setCame(taken);
          return;
        }
        setTrouble('');
      } catch (error) {
        if (over) return;
        // Without a line the next round asks again; a history that cannot
        // be read will not get better, and the person may go on without.
        setTrouble(words(error));
        setLate(true);
      }
      timer = setTimeout(ask, 1500);
    };
    timer = setTimeout(ask, 600);
    return () => {
      over = true;
      clearTimeout(timer);
      clearTimeout(patience);
    };
  }, [came, session]);

  const open = (skip: boolean) => {
    setLeaving(true);
    session.historyEnd(skip).catch((error) => {
      setLeaving(false);
      setTrouble(words(error));
    });
  };

  if (came) {
    return (
      <main class="app center">
        <section class="card first pop">
          <Logo size={56} />
          <h1>Tutto pronto</h1>
          <p>
            {came.messages > 0
              ? `Dal computer ${came.chats === 1 ? 'è arrivata 1 chat' : `sono arrivate ${came.chats} chat`}, con ${
                  came.messages === 1 ? '1 messaggio' : `${came.messages} messaggi`
                }.`
              : 'Questo telefono è collegato al tuo account.'}
          </p>
          {trouble && (
            <p class="warning" role="alert">
              {trouble}
            </p>
          )}
          <button type="button" class="wide press" disabled={leaving} onClick={() => open(false)}>
            Apri Trillo
          </button>
        </section>
      </main>
    );
  }
  return (
    <main class="app center">
      <section class="card first pop" aria-busy="true">
        <Logo size={56} />
        <h1>Porto qui le tue chat</h1>
        <p>Arrivano cifrate direttamente dal tuo computer: il server non le può leggere.</p>
        <p class="waiting" role="status">
          <span class="pulse" aria-hidden="true" />
          Tieni Trillo aperto sul computer finché non finisce.
        </p>
        {trouble && (
          <p class="warning" role="alert">
            {trouble}
          </p>
        )}
        {late && (
          <button type="button" class="wide quiet press" disabled={leaving} onClick={() => open(true)}>
            Continua senza le chat di prima
          </button>
        )}
      </section>
    </main>
  );
}

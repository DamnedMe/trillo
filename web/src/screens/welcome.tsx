// Before there is an account on this phone: the engine starting, the link
// with a computer (after its QR code), or a new person with the team code.

import { useEffect, useRef, useState } from 'preact/hooks';

import type { StartFailure } from '../engine/protocol';
import { words, type Session } from '../session';
import { codeIn, linkAddress, markTried } from '../home';
import { isIos, isStandalone } from '../push';
import { Icon, Logo } from '../ui/icons';
import { HomeSteps, PushFacts } from './notify';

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
        <Logo size={88} loading />
      </span>
      <span class="splash-name" aria-hidden="true">
        Trillo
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
  /** An iPhone in a browser tab: how to put Trillo on the Home Screen. */
  | { name: 'home' }
  /** Added: what to do now, and the code to carry over by hand if need be. */
  | { name: 'home-done' }
  /** In the app on the Home Screen: the code copied in Safari goes here. */
  | { name: 'paste' }
  | { name: 'linking'; code: string }
  | { name: 'code'; digits: string }
  | { name: 'refused' };

export function Welcome({
  session,
  linkCode,
  homeFirst,
}: {
  session: Session;
  linkCode: string | null;
  homeFirst: boolean;
}) {
  const [step, setStep] = useState<Step>(
    homeFirst ? { name: 'home' } : linkCode ? { name: 'linking', code: linkCode } : { name: 'intro' },
  );
  const [copied, setCopied] = useState(false);
  const [pasted, setPasted] = useState('');
  // On an iPhone, the app on the Home Screen: a code scanned with the
  // camera opens Safari, and comes here by copy and paste.
  const fromIcon = isIos() && isStandalone();

  // With a code (from the computer's QR, or pasted), the link starts by itself.
  const linking = step.name === 'linking' ? step.code : null;
  useEffect(() => {
    if (!linking) return;
    markTried(linking);
    session.linkBegin(linking, deviceName()).then(
      (digits) => setStep({ name: 'code', digits }),
      (error: unknown) =>
        setStep({
          name: 'intro',
          note: `Il codice non vale più (${words(error)}). Sul computer chiedi un «Nuovo codice»${
            fromIcon ? ', inquadralo, copialo e incollalo qui.' : ' e inquadralo.'
          }`,
        }),
    );
  }, [linking, session]);

  /** Leaves the Home Screen for later: Trillo stays in this browser tab. */
  const stayInTab = () => {
    history.replaceState(null, '', location.pathname + location.search);
    setStep(linkCode ? { name: 'linking', code: linkCode } : { name: 'intro' });
  };
  const copyCode = () => {
    if (!linkCode) return;
    navigator.clipboard.writeText(linkAddress(linkCode)).then(
      () => setCopied(true),
      () => setCopied(false),
    );
  };
  const usePasted = (text: string) => {
    const code = codeIn(text);
    if (code) setStep({ name: 'linking', code });
    else setPasted(text);
  };
  const pasteFromPhone = () => {
    // The phone asks the person before handing over what was copied.
    navigator.clipboard?.readText().then(usePasted, () => {});
  };
  /** The icon's one tap: what Safari copied links the phone at once; anything else opens the field. */
  const pasteAndLink = () => {
    const toField = (text: string) => {
      setPasted(text);
      setStep({ name: 'paste' });
    };
    if (!navigator.clipboard?.readText) {
      toField('');
      return;
    }
    navigator.clipboard.readText().then(
      (text) => {
        const code = codeIn(text);
        if (code) setStep({ name: 'linking', code });
        else toField(text);
      },
      () => toField(''),
    );
  };
  /** Added to the Home Screen: the code is copied too, for an icon that did not bring it along. */
  const added = () => {
    copyCode();
    setStep({ name: 'home-done' });
  };
  const pastedCode = codeIn(pasted);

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
            Per avere qui le tue chat, apri Trillo sul computer, clicca sul tuo profilo in alto a destra, scegli
            «Telefono e dispositivi» e inquadra il codice con la fotocamera.
            {fromIcon && ' Si apre Safari: lì tocca «Fatto, l\'ho aggiunta», poi torna qui e tocca «Incolla e collega».'}
          </p>
          {step.note && (
            <p class="warning" role="alert">
              {step.note}
            </p>
          )}
          {fromIcon && (
            <button type="button" class="wide primary press" onClick={pasteAndLink}>
              <Icon name="paste" size={18} />
              Incolla e collega
            </button>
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
      {step.name === 'home' && (
        <section class="card first pop">
          <Logo size={56} />
          <h1>Trillo sul tuo iPhone</h1>
          <p>Aggiungilo alla schermata Home: si apre a tutto schermo come un'app e può mandarti notifiche e trilli.</p>
          <HomeSteps last={linkCode ? 'Il collegamento riparte da lì' : 'Da lì colleghi il telefono'} />
          <p class="hint">Niente App Store e nessun costo. Si aggiorna da sola.</p>
          <button type="button" class="wide primary press" onClick={added}>
            Fatto, l'ho aggiunta
          </button>
          <button type="button" class="wide quiet press" onClick={stayInTab}>
            Continua in Safari, senza notifiche
          </button>
        </section>
      )}
      {step.name === 'home-done' && (
        <section class="card first pop">
          <Logo size={56} />
          <h1>Ora apri Trillo dalla nuova icona</h1>
          <p>
            {linkCode
              ? 'Si collega da sola, senza copiare niente: questa pagina di Safari la puoi chiudere.'
              : 'Da lì colleghi il telefono: questa pagina di Safari la puoi chiudere.'}
          </p>
          {linkCode && (
            <>
              <p class="fine">
                {copied
                  ? 'Il codice è anche copiato: se l\'icona te lo chiede, lì basta toccare «Incolla e collega».'
                  : 'Se l\'icona ti chiede il codice, copialo da qui e lì tocca «Incolla e collega».'}{' '}
                Vale cinque minuti da quando è comparso sul computer: se è scaduto, chiedine uno nuovo e inquadralo.
              </p>
              <button type="button" class="wide soft press" onClick={copyCode}>
                <Icon name={copied ? 'check' : 'copy'} size={18} />
                {copied ? 'Codice copiato' : 'Copia il codice'}
              </button>
            </>
          )}
          <button type="button" class="wide quiet press" onClick={() => setStep({ name: 'home' })}>
            Rivedi i passi
          </button>
        </section>
      )}
      {step.name === 'paste' && (
        <form
          class="card first pop"
          onSubmit={(e) => {
            e.preventDefault();
            if (pastedCode) setStep({ name: 'linking', code: pastedCode });
          }}
        >
          <Logo size={56} />
          <h1>Incolla il codice</h1>
          <p>
            Inquadra il codice del computer con la fotocamera: si apre Safari. Lì tocca «Fatto, l'ho aggiunta», poi
            torna qui e incolla.
          </p>
          <label class="field">
            <span>Codice di collegamento</span>
            <input
              value={pasted}
              onInput={(e) => setPasted(e.currentTarget.value)}
              placeholder="Tieni premuto e scegli Incolla"
              autocomplete="off"
              autocapitalize="off"
              spellcheck={false}
              enterkeyhint="go"
            />
          </label>
          {pasted.trim() !== '' && !pastedCode && (
            <p class="warning" role="alert">
              Questo non è un codice di collegamento: copialo di nuovo dalla pagina di Safari.
            </p>
          )}
          {pastedCode ? (
            <button type="submit" class="wide primary press">
              Collega questo telefono
            </button>
          ) : (
            <button type="button" class="wide primary press" onClick={pasteFromPhone}>
              Incolla
            </button>
          )}
          <button type="button" class="wide quiet press" onClick={() => setStep({ name: 'intro' })}>
            Indietro
          </button>
        </form>
      )}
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
          <h1>Collego questo telefono…</h1>
          <p>Il computer lo collega da solo: tienilo acceso con Trillo aperto.</p>
          <p class="waiting" role="status">
            <span class="pulse" aria-hidden="true" />
            Aspetto il computer…
          </p>
          <p class="fine">
            Se il computer chiede di confermare (succede con Trillo non aggiornato), controlla che mostri questo
            stesso codice:
          </p>
          <p class="digits" aria-label={`Codice di sicurezza ${step.digits}`}>
            {step.digits}
          </p>
          <button
            type="button"
            class="wide quiet press"
            onClick={() =>
              setStep({
                name: 'intro',
                note: 'Collegamento annullato. Se sul computer questo telefono risulta collegato, scollegalo da «Telefono e dispositivi».',
              })
            }
          >
            Annulla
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

  // Asked here, at the end of the link, where it is expected; whoever
  // says "later" finds it in the settings.
  const canAsk = session.state.push === 'off';
  const withPush = () => {
    setLeaving(true);
    setTrouble('');
    // Straight from the tap: the phone shows its question only then.
    session.enablePush().then(
      () => open(false),
      (error: unknown) => {
        setLeaving(false);
        setTrouble(`Non riesco ad attivare le notifiche: ${words(error)} Puoi farlo più tardi dalle impostazioni.`);
      },
    );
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
          {canAsk && (
            <>
              <p>Attiva le notifiche per ricevere messaggi, chiamate e trilli anche a schermo spento.</p>
              <PushFacts />
            </>
          )}
          {trouble && (
            <p class="warning" role="alert">
              {trouble}
            </p>
          )}
          {canAsk ? (
            <>
              <button type="button" class="wide primary press" disabled={leaving} onClick={withPush}>
                <Icon name="bell" size={18} />
                Attiva le notifiche
              </button>
              <button type="button" class="wide quiet press" disabled={leaving} onClick={() => open(false)}>
                Più tardi
              </button>
            </>
          ) : (
            <button type="button" class="wide press" disabled={leaving} onClick={() => open(false)}>
              Apri Trillo
            </button>
          )}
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

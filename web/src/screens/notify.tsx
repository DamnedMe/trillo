// Notifications: the question to the person, and what to do on a phone
// that cannot have them the way it is opened now.

import { useState } from 'preact/hooks';

import { isIos } from '../push';
import { words, type Session, type State } from '../session';
import { Icon } from '../ui/icons';

/** The three steps that put Trillo on an iPhone's Home Screen. */
export function HomeSteps({ last }: { last: string }) {
  const safari = !/CriOS|FxiOS|EdgiOS/.test(navigator.userAgent);
  return (
    <ol class="steps">
      <li>
        <span class="tile">
          <Icon name="share" size={19} />
        </span>
        <span class="two-lines">
          <b>Tocca Condividi</b>
          <span>{safari ? 'Nella barra di Safari, in basso' : 'Nel menu del browser'}</span>
        </span>
        <span class="step-n">1</span>
      </li>
      <li>
        <span class="tile">
          <Icon name="add_box" size={19} />
        </span>
        <span class="two-lines">
          <b>Aggiungi alla schermata Home</b>
          <span>Scorri l'elenco: è tra le azioni</span>
        </span>
        <span class="step-n">2</span>
      </li>
      <li>
        <span class="tile accent">
          <Icon name="chat" size={19} />
        </span>
        <span class="two-lines">
          <b>Apri Trillo dalla nuova icona</b>
          <span>{last}</span>
        </span>
        <span class="step-n">3</span>
      </li>
    </ol>
  );
}

/** One line on where this phone stands, for the settings and the home. */
export function pushLine(state: State): { title: string; desc: string } {
  switch (state.push) {
    case 'on':
      return { title: 'Notifiche attive', desc: 'Arrivano anche con Trillo chiuso' };
    case 'off':
      return { title: 'Notifiche spente', desc: 'Con Trillo chiuso non ti arriva nulla' };
    case 'blocked':
      return { title: 'Notifiche bloccate', desc: 'Le ha bloccate il telefono' };
    case 'needs-home':
      return { title: 'Notifiche non disponibili qui', desc: 'Su iPhone solo dall\'icona sulla Home' };
    case 'unsupported':
      return { title: 'Notifiche non disponibili', desc: 'Questo browser non le riceve' };
    case 'checking':
      return { title: 'Notifiche', desc: 'Controllo…' };
  }
}

/**
 * What a sheet about notifications holds: the question, or the way out
 * for a phone that cannot have them now. `done` closes it; `later` (the
 * person said "not now") may also stop asking.
 */
export function PushAsk({
  session,
  state,
  done,
  later,
}: {
  session: Session;
  state: State;
  done: () => void;
  later?: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [trouble, setTrouble] = useState('');

  const enable = () => {
    setBusy(true);
    setTrouble('');
    // Straight from the tap: the phone shows its question only then.
    session.enablePush().then(
      () => {
        setBusy(false);
        // "No" to the phone's question leaves the sheet open on what to do.
        if (session.push.status === 'on') done();
      },
      (error: unknown) => {
        setBusy(false);
        setTrouble(`Non riesco ad attivarle: ${words(error)}`);
      },
    );
  };

  if (state.push === 'needs-home') {
    return (
      <>
        <div class="sheet-head">
          <h2>Trillo sul tuo iPhone</h2>
          <p>
            Aggiungilo alla schermata Home: si apre a tutto schermo come un'app e può mandarti notifiche e trilli.
          </p>
        </div>
        <HomeSteps last="Lì colleghi il telefono e attivi le notifiche" />
        <p class="hint">
          Sull'iPhone l'icona tiene le sue chat separate da Safari: dopo averla aggiunta, il telefono va collegato da
          lì, dal computer, con «Telefono e dispositivi».
        </p>
        <div class="sheet-actions">
          <button type="button" class="wide soft press" onClick={done}>
            Ho capito
          </button>
        </div>
      </>
    );
  }
  if (state.push === 'blocked') {
    return (
      <>
        <div class="sheet-head">
          <h2>Notifiche bloccate</h2>
          <p>
            Il telefono non lascia più che Trillo le chieda. Per riaverle apri le impostazioni del telefono
            {isIos() ? ', poi «Notifiche», poi «Trillo»,' : ', poi le notifiche di questo sito o di questa app,'} e
            consentile. Al ritorno qui le trovi da attivare.
          </p>
        </div>
        <div class="sheet-actions">
          <button type="button" class="wide soft press" onClick={done}>
            Ho capito
          </button>
        </div>
      </>
    );
  }
  if (state.push === 'on') {
    return (
      <>
        <div class="sheet-head">
          <h2>Notifiche attive</h2>
          <p>Messaggi, chiamate e trilli ti arrivano anche con Trillo chiuso.</p>
        </div>
        <div class="sheet-actions">
          <button type="button" class="wide soft press" onClick={done}>
            Bene
          </button>
        </div>
      </>
    );
  }
  return (
    <>
      <div class="sheet-head">
        <h2>Attiva le notifiche</h2>
        <p>Per ricevere messaggi, chiamate e trilli anche a schermo spento.</p>
      </div>
      <PushFacts />
      {trouble && (
        <p class="warning" role="alert">
          {trouble}
        </p>
      )}
      <div class="sheet-actions">
        <button
          type="button"
          class="wide primary press"
          disabled={busy || state.push !== 'off'}
          onClick={enable}
        >
          <Icon name="bell" size={18} />
          {busy ? 'Attivo…' : 'Attiva le notifiche'}
        </button>
        <button type="button" class="wide quiet press" onClick={later ?? done}>
          Più tardi
        </button>
      </div>
    </>
  );
}

/** What a notification says and does not say. */
export function PushFacts() {
  return (
    <ul class="facts">
      <li>
        <Icon name="lock" size={17} />
        <span>Una notifica dice chi ti scrive, non cosa: il testo lo legge solo Trillo, qui sul telefono.</span>
      </li>
      <li>
        <Icon name="call" size={17} />
        <span>Una chiamata in arrivo compare come notifica: toccala per rispondere.</span>
      </li>
    </ul>
  );
}

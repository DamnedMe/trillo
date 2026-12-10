// "Verifica del telefono": checks on the phone itself whether Trillo can
// run there. Nothing is sent anywhere: the result leaves the phone only if
// its owner copies it.

import { useEffect, useState } from 'preact/hooks';

import { EngineError, type EngineClient } from './engine/client';
import type { SelfTest } from './engine/protocol';

type State = 'wait' | 'ok' | 'warn' | 'fail';

interface Row {
  id: string;
  title: string;
  state: State;
  detail?: string;
  ms?: number;
  /** Without it Trillo cannot run at all. */
  needed?: boolean;
}

const ENGINE_ROWS: { id: string; title: string }[] = [
  { id: 'engine', title: 'Motore di Trillo' },
  { id: 'storage', title: 'Spazio privato del browser' },
  { id: 'archive', title: 'Archivio delle chat' },
  { id: 'counter', title: 'L\'archivio resta tra una visita e l\'altra' },
  { id: 'mls', title: 'Cifratura dei messaggi' },
  { id: 'files', title: 'Cifratura dei file' },
  { id: 'server', title: 'Collegamento al server' },
];

function isStandalone(): boolean {
  return (
    matchMedia('(display-mode: standalone)').matches ||
    (navigator as { standalone?: boolean }).standalone === true
  );
}

function megabytes(bytes: number): string {
  return bytes >= 1024 ** 3
    ? `${(bytes / 1024 ** 3).toFixed(1).replace('.', ',')} GB`
    : `${Math.round(bytes / 1024 ** 2)} MB`;
}

/** What the browser itself says it can do; asks no permission. */
async function deviceRows(): Promise<Row[]> {
  const rows: Row[] = [];
  rows.push({
    id: 'https',
    title: 'Pagina sicura (HTTPS)',
    state: isSecureContext ? 'ok' : 'fail',
    detail: isSecureContext ? undefined : 'Apri l\'indirizzo che comincia con https://',
    needed: true,
  });

  const home = isStandalone();
  rows.push({
    id: 'home',
    title: 'Aperta dalla schermata Home',
    state: home ? 'ok' : 'warn',
    detail: home ? undefined : 'Per ora è aperta nel browser. Va bene per questa verifica.',
  });

  const push = 'serviceWorker' in navigator && 'PushManager' in globalThis && 'Notification' in globalThis;
  rows.push({
    id: 'push',
    title: 'Notifiche',
    state: push ? 'ok' : 'warn',
    detail: push
      ? `Disponibili (permesso: ${notificationState()})`
      : home
        ? 'Questo browser non le offre.'
        : 'Su iPhone arrivano solo dopo aver aggiunto Trillo alla schermata Home.',
  });

  const calls = 'RTCPeerConnection' in globalThis && !!navigator.mediaDevices?.getUserMedia;
  rows.push({
    id: 'calls',
    title: 'Chiamate audio e video',
    state: calls ? 'ok' : 'warn',
    detail: calls ? undefined : 'Questo browser non offre microfono e videocamera alle pagine.',
  });

  const sealed =
    'RTCRtpScriptTransform' in globalThis ||
    ('RTCRtpSender' in globalThis && 'createEncodedStreams' in RTCRtpSender.prototype);
  rows.push({
    id: 'calls-e2e',
    title: 'Chiamate cifrate da un capo all\'altro',
    state: sealed ? 'ok' : 'warn',
    detail: sealed ? undefined : 'Questo browser non lascia cifrare audio e video alla pagina.',
  });

  let space: string | undefined;
  let kept: boolean | undefined;
  try {
    const estimate = await navigator.storage.estimate();
    if (estimate.quota !== undefined) {
      space = `${megabytes(Math.max(0, estimate.quota - (estimate.usage ?? 0)))} a disposizione.`;
    }
    kept = await navigator.storage.persisted();
  } catch {
    // Reported below as unknown.
  }
  rows.push({
    id: 'space',
    title: 'Spazio per l\'archivio',
    state: space ? 'ok' : 'warn',
    detail:
      (space ?? 'Il browser non lo dice.') +
      (kept === true ? ' Il browser si impegna a non cancellarlo.' : kept === false ? ' Il browser può liberarlo se lo spazio manca.' : ''),
  });
  return rows;
}

function notificationState(): string {
  switch (Notification.permission) {
    case 'granted':
      return 'concesso';
    case 'denied':
      return 'negato';
    default:
      return 'non ancora chiesto';
  }
}

function waiting(): Row[] {
  return ENGINE_ROWS.map((row) => ({ ...row, state: 'wait' as State, needed: true }));
}

function failFrom(rows: Row[], id: string, detail: string): Row[] {
  let reached = false;
  return rows.map((row) => {
    if (row.id === id) {
      reached = true;
      return { ...row, state: 'fail' as State, detail };
    }
    return reached ? { ...row, state: 'warn' as State, detail: 'Non provato.' } : row;
  });
}

function withSelfTest(rows: Row[], test: SelfTest): Row[] {
  return rows.map((row) => {
    const step = test.steps.find((s) => s.name === row.id);
    if (!step) return row;
    if (!step.ok) return { ...row, state: 'fail' as State, ms: step.ms, detail: step.error };
    if (row.id === 'counter') {
      const visits = test.visits ?? 1;
      return visits > 1
        ? { ...row, state: 'ok' as State, ms: step.ms, detail: `Ritrovato: è la visita numero ${visits}.` }
        : {
            ...row,
            state: 'warn' as State,
            ms: step.ms,
            detail: 'Prima visita: chiudi la pagina, riaprila e questa riga diventa verde.',
            needed: false,
          };
    }
    return { ...row, state: 'ok' as State, ms: step.ms, detail: row.id === 'archive' && test.sqlite ? `SQLite ${test.sqlite}` : undefined };
  });
}

async function engineRows(engine: EngineClient, show: (rows: Row[]) => void): Promise<Row[]> {
  let rows = waiting();
  const set = (id: string, patch: Partial<Row>) => {
    rows = rows.map((row) => (row.id === id ? { ...row, ...patch } : row));
    show(rows);
  };
  try {
    const started = await engine.start();
    set('engine', { state: 'ok', ms: started.wasmMs });
    set('storage', { state: 'ok', ms: started.storageMs });
  } catch (e) {
    const error = e instanceof EngineError ? e : new EngineError(String(e));
    if (error.failure === 'storage') {
      set('engine', { state: 'ok' });
      rows = failFrom(rows, 'storage', `${error.message} Succede in navigazione privata o con un browser vecchio.`);
    } else {
      rows = failFrom(rows, 'engine', error.message);
    }
    show(rows);
    return rows;
  }
  try {
    rows = withSelfTest(rows, await engine.selftest(location.origin));
  } catch (e) {
    // The self-test stopped half way: it cannot say at which step.
    rows = failFrom(rows, 'archive', `Il motore si è fermato (${e instanceof Error ? e.message : String(e)}).`);
  }
  show(rows);
  return rows;
}

function verdict(rows: Row[]): { title: string; text: string } {
  if (rows.some((row) => row.state === 'wait')) {
    return { title: 'Sto controllando questo telefono…', text: 'Ci vogliono pochi secondi.' };
  }
  const broken = rows.filter((row) => row.needed && row.state === 'fail');
  if (broken.length > 0) {
    return {
      title: 'Qui Trillo non può ancora funzionare',
      text: `Da sistemare: ${broken.map((row) => row.title.toLowerCase()).join(', ')}.`,
    };
  }
  const notes = rows.filter((row) => row.state !== 'ok').length;
  return {
    title: 'Questo telefono può far girare Trillo',
    text:
      notes === 0
        ? 'Tutti i controlli sono passati.'
        : `Le parti indispensabili funzionano. ${notes === 1 ? 'Una riga ha' : `${notes} righe hanno`} una nota da leggere.`,
  };
}

const MARK: Record<State, string> = { wait: '…', ok: '✓', warn: '!', fail: '✕' };
const WORD: Record<State, string> = { wait: 'in corso', ok: 'ok', warn: 'nota', fail: 'NO' };

function reportText(rows: Row[]): string {
  const lines = rows.map(
    (row) =>
      `${WORD[row.state].padEnd(5)} ${row.title}${row.ms !== undefined ? ` (${row.ms} ms)` : ''}${row.detail ? ` — ${row.detail}` : ''}`,
  );
  return [`Verifica Trillo · ${new Date().toISOString()}`, navigator.userAgent, `${screen.width}×${screen.height} · ${isStandalone() ? 'dalla Home' : 'nel browser'}`, '', ...lines].join('\n');
}

function Rows({ rows }: { rows: Row[] }) {
  return (
    <ul class="rows">
      {rows.map((row) => (
        <li class="row" key={row.id} data-id={row.id} data-state={row.state}>
          <span class="mark" aria-hidden="true">
            {MARK[row.state]}
          </span>
          <span class="what">
            <b>{row.title}</b>
            {row.detail && <span>{row.detail}</span>}
          </span>
          {row.ms !== undefined && <span class="time">{row.ms} ms</span>}
          <span class="sr">{WORD[row.state]}</span>
        </li>
      ))}
    </ul>
  );
}

export function Diagnosis({ engine }: { engine: EngineClient }) {
  const [device, setDevice] = useState<Row[]>([]);
  const [core, setCore] = useState<Row[]>(waiting());
  const [copied, setCopied] = useState<'no' | 'yes' | 'manual'>('no');

  useEffect(() => {
    void deviceRows().then(setDevice);
    void engineRows(engine, setCore);
  }, [engine]);

  const all = [...core, ...device];
  const done = !all.some((row) => row.state === 'wait') && device.length > 0;
  const summary = verdict(all);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(reportText(all));
      setCopied('yes');
    } catch {
      // No clipboard here: show the text to select by hand.
      setCopied('manual');
    }
  };

  return (
    <main class="page">
      <header class="brand">
        <svg viewBox="14 14 100 100" role="img" aria-label="Trillo">
          <path d={BUBBLE} fill="#DB2777" opacity=".9" transform="translate(-8 6)" />
          <path d={BUBBLE} fill="#F9A8D4" opacity=".55" transform="translate(8 -5)" />
          <path d={BUBBLE} class="ink" />
          <circle cx="50" cy="60" r="5.5" class="dot" />
          <circle cx="64" cy="60" r="5.5" class="dot" />
          <circle cx="78" cy="60" r="5.5" class="dot" />
        </svg>
        <div>
          <h1>Trillo</h1>
          <p>Verifica del telefono</p>
        </div>
      </header>

      <section class="glass verdict" aria-live="polite" data-done={done ? 'yes' : 'no'}>
        <h2>{summary.title}</h2>
        <p>{summary.text}</p>
      </section>

      <section class="glass group" aria-label="Il motore di Trillo">
        <h2>Il motore di Trillo su questo telefono</h2>
        <Rows rows={core} />
      </section>

      <section class="glass group" aria-label="Cosa offre questo browser">
        <h2>Cosa offre questo browser</h2>
        <Rows rows={device} />
      </section>

      <div class="actions">
        <button type="button" class="button" disabled={!done} onClick={copy}>
          {copied === 'yes' ? 'Copiato' : 'Copia il risultato'}
        </button>
        <button type="button" class="button quiet" onClick={() => location.reload()}>
          Ripeti la verifica
        </button>
      </div>
      {copied === 'manual' && <textarea class="report" readOnly value={reportText(all)} aria-label="Risultato da copiare" />}
      <p class="note">
        Questa pagina non invia niente: il risultato resta sul telefono finché non lo copi tu. L'app vera per telefono è in
        costruzione e arriverà a questo stesso indirizzo.
      </p>
    </main>
  );
}

const BUBBLE = 'M64 30c-21 0-36 13-36 30 0 9 4 16 11 22l-4 14 15-8c4 1 9 2 14 2 21 0 36-13 36-30S85 30 64 30Z';

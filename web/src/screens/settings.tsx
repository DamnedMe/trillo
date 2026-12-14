// Impostazioni: a list of categories; each opens its own page (one step
// of the history, so the phone's "back" returns to the list).

import { useEffect, useState } from 'preact/hooks';

import type { Device, Presence } from '../engine/protocol';
import { install, useApk, useInstall } from '../install';
import { sizeLabel } from '../media';
import { words, type Session, type State } from '../session';
import { archivedRow, setArchivedRow } from '../prefs';
import { currentTheme, setTheme, type Theme } from '../theme';
import type { Route } from '../app';
import { Avatar } from '../ui/avatar';
import { Icon, type IconName } from '../ui/icons';
import { Sheet } from '../ui/sheet';
import { PushAsk, pushLine } from './notify';

const STATUSES: { presence: Presence; label: string; desc: string; dot: string }[] = [
  { presence: 'automatic', label: 'Automatico', desc: 'in base alla tua attività', dot: 'online' },
  { presence: 'available', label: 'Disponibile', desc: 'anche se sei inattivo', dot: 'online' },
  { presence: 'busy', label: 'Occupato', desc: 'ricevi tutto, gli altri lo sanno', dot: 'busy' },
  { presence: 'do_not_disturb', label: 'Non disturbare', desc: 'notifiche e trilli in silenzio', dot: 'busy' },
  { presence: 'away', label: 'Assente', desc: 'lontano dal lavoro', dot: 'away' },
  { presence: 'invisible', label: 'Invisibile', desc: 'appari offline ma usi tutto', dot: 'none' },
];

export type Category = 'profilo' | 'aspetto' | 'notifiche' | 'dispositivi' | 'team' | 'aggiornamento';

const TITLES: Record<Category, string> = {
  profilo: 'Profilo',
  aspetto: 'Aspetto',
  notifiche: 'Notifiche',
  dispositivi: 'Dispositivi',
  team: 'Team e account',
  aggiornamento: 'Aggiornamento software',
};

declare const __TRILLO_VERSION__: string;
const VERSION = __TRILLO_VERSION__;

const dayMonthYear = new Intl.DateTimeFormat('it-IT', { day: 'numeric', month: 'long', year: 'numeric' });

/** "il 10 dicembre 2026", "l'11 dicembre 2026". */
function onDate(ms: number): string {
  const elided = [1, 8, 11].includes(new Date(ms).getDate());
  return `${elided ? 'l\'' : 'il '}${dayMonthYear.format(ms)}`;
}

function isPhone(device: Device): boolean {
  return /iphone|ipad|android|telefono|browser/i.test(device.name);
}

export function Settings({
  session,
  state,
  back,
  go,
  cat,
}: {
  session: Session;
  state: State;
  back: () => void;
  go: (next: Route) => void;
  cat?: Category;
}) {
  const me = session.me;
  const [theme, setShown] = useState<Theme>(currentTheme());
  const [showArchived, setShowArchived] = useState(archivedRow());
  const [note, setNote] = useState(me?.status ?? '');
  const [error, setError] = useState('');
  const [sure, setSure] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const [asking, setAsking] = useState(false);
  const [pushTrouble, setPushTrouble] = useState('');
  const push = pushLine(state);
  const app = useInstall();
  const apk = useApk();
  const stopPush = () => {
    setPushTrouble('');
    session.disablePush().catch((failure: unknown) => setPushTrouble(`Non riesco a spegnerle: ${words(failure)}`));
  };

  useEffect(() => {
    session.loadDevices().catch(() => {
      // Without a line the list stays as it was.
    });
  }, [session]);

  const pick = (next: Theme) => {
    setTheme(next);
    setShown(next);
  };
  const change = async (presence: Presence, status?: string) => {
    setError('');
    try {
      await session.setPresence(presence, status);
    } catch (failure) {
      setError(`Non riesco a cambiare lo stato: ${words(failure)}`);
    }
  };
  const [photoBusy, setPhotoBusy] = useState(false);
  const photo = async (picked: Blob | null) => {
    setError('');
    setPhotoBusy(true);
    try {
      await (picked ? session.setPhoto(picked) : session.removePhoto());
    } catch (failure) {
      setError(`Non riesco a cambiare la foto: ${words(failure)}`);
    } finally {
      setPhotoBusy(false);
    }
  };
  const saveNote = () => {
    if (me && note.trim() !== me.status) void change(me.presence, note.trim());
  };
  const unlink = async () => {
    if (!sure) {
      setSure(true);
      return;
    }
    setLeaving(true);
    setError('');
    try {
      await session.unlinkThisPhone();
    } catch (failure) {
      setError(`Non riesco a scollegare questo telefono: ${words(failure)}`);
      setLeaving(false);
      setSure(false);
    }
  };

  const mine = STATUSES.find((status) => status.presence === me?.presence) ?? STATUSES[0]!;
  const devices = state.devices;

  const rows: { cat: Category; icon: IconName; sub: string }[] = [
    { cat: 'aspetto', icon: theme === 'scuro' ? 'moon' : 'sun', sub: theme === 'scuro' ? 'Tema scuro' : 'Tema chiaro' },
    { cat: 'notifiche', icon: state.push === 'on' ? 'bell' : 'mute', sub: push.title },
    {
      cat: 'dispositivi',
      icon: 'phone',
      sub: devices
        ? devices.length === 1
          ? '1 dispositivo collegato'
          : `${devices.length} dispositivi collegati`
        : 'Telefoni e computer',
    },
    { cat: 'team', icon: 'shield', sub: 'Server, cifratura, verifica' },
    { cat: 'aggiornamento', icon: 'retry', sub: `Versione ${VERSION}` },
  ];

  return (
    <main key={cat ?? 'elenco'} class={`app sheet ${cat ? 'slide' : 'pop'}`}>
      <header class="glass bar">
        <button type="button" class="icon press" aria-label="Torna indietro" onClick={back}>
          <Icon name="back" />
        </button>
        <div class="bar-text">
          <h1 class="big">{cat ? TITLES[cat] : 'Impostazioni'}</h1>
        </div>
        <button
          type="button"
          class="icon soft press"
          aria-label={theme === 'scuro' ? 'Passa al tema chiaro' : 'Passa al tema scuro'}
          onClick={() => pick(theme === 'scuro' ? 'chiaro' : 'scuro')}
        >
          <Icon name={theme === 'scuro' ? 'sun' : 'moon'} size={20} />
        </button>
      </header>

      <div class="scroll fade">
        {!cat && (
          <>
            <section class="card people" aria-label="Il tuo profilo">
              <button type="button" class="person press" onClick={() => go({ name: 'settings', cat: 'profilo' })}>
                <Avatar id={me?.id ?? ''} name={me?.name ?? ''} size="big" presence={me?.presence} />
                <span class="two-lines">
                  <b class="display name">{me?.name ?? ''}</b>
                  <span>{me?.status || `${mine.label} · ${mine.desc}`}</span>
                </span>
                <Icon name="next" size={18} />
              </button>
            </section>
            <nav class="card people" aria-label="Categorie">
              {rows.map((row) => (
                <button
                  key={row.cat}
                  type="button"
                  class="person press"
                  onClick={() => go({ name: 'settings', cat: row.cat })}
                >
                  <span class="tile">
                    <Icon name={row.icon} size={19} />
                  </span>
                  <span class="two-lines">
                    <b>{TITLES[row.cat]}</b>
                    <span>{row.sub}</span>
                  </span>
                  <Icon name="next" size={18} />
                </button>
              ))}
            </nav>
          </>
        )}
        {cat === 'profilo' && (
          <>
            <section class="card block" aria-label="Profilo e stato">
              <div class="profile">
                {/* The round is the button that picks a photo from the gallery. */}
                <label class={`photo-pick press${photoBusy ? ' busy' : ''}`} aria-label="Scegli la foto profilo">
                  <Avatar id={me?.id ?? ''} name={me?.name ?? ''} size="big" presence={me?.presence} />
                  <span class="photo-badge" aria-hidden="true">
                    <Icon name="camera" size={14} stroke={2.2} />
                  </span>
                  <input
                    type="file"
                    accept="image/*"
                    hidden
                    disabled={photoBusy}
                    onChange={(e) => {
                      const picked = e.currentTarget.files?.[0] ?? null;
                      e.currentTarget.value = '';
                      if (picked) void photo(picked);
                    }}
                  />
                </label>
                <div class="two-lines">
                  <b class="display name">{me?.name ?? ''}</b>
                  <span>
                    {mine.label} · {mine.desc}
                  </span>
                  {me?.avatar && (
                    <button type="button" class="link-button" disabled={photoBusy} onClick={() => void photo(null)}>
                      Togli la foto
                    </button>
                  )}
                </div>
              </div>
              <div class="statuses" role="radiogroup" aria-label="Il tuo stato">
                {STATUSES.map((status) => (
                  <button
                    key={status.presence}
                    type="button"
                    role="radio"
                    class="status press"
                    aria-checked={status.presence === me?.presence}
                    onClick={() => void change(status.presence)}
                  >
                    <span class={`status-dot status-${status.dot}`} aria-hidden="true" />
                    {status.label}
                  </button>
                ))}
              </div>
              <label class="sr" for="nota-stato">
                Messaggio di stato
              </label>
              <input
                id="nota-stato"
                class="soft-field"
                value={note}
                onInput={(e) => setNote(e.currentTarget.value)}
                onBlur={saveNote}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') e.currentTarget.blur();
                }}
                placeholder="Scrivi un messaggio di stato…"
                maxLength={80}
                autocomplete="off"
                enterkeyhint="done"
              />
              {error && (
                <p class="warning" role="alert">
                  {error}
                </p>
              )}
            </section>
          </>
        )}
        {cat === 'aspetto' && (
          <>
            <section class="card strip" aria-label="Aspetto">
              <span>Tema</span>
              <div class="segmented" role="radiogroup" aria-label="Tema" data-at={theme === 'scuro' ? 1 : 0}>
                <span class="thumb" aria-hidden="true" />
                <button type="button" role="radio" class="press" aria-checked={theme === 'chiaro'} onClick={() => pick('chiaro')}>
                  <Icon name="sun" size={17} />
                  Chiaro
                </button>
                <button type="button" role="radio" class="press" aria-checked={theme === 'scuro'} onClick={() => pick('scuro')}>
                  <Icon name="moon" size={17} />
                  Scuro
                </button>
              </div>
            </section>
            <section class="card strip" aria-label="Elenco delle chat">
              <label class="two-lines" for="riga-archiviate">
                <b>Riga «Archiviate»</b>
                <span>In cima all'elenco. Se la nascondi, le chat archiviate si trovano con la ricerca.</span>
              </label>
              <input
                id="riga-archiviate"
                type="checkbox"
                role="switch"
                class="switch"
                checked={showArchived}
                onChange={(e) => {
                  setArchivedRow(e.currentTarget.checked);
                  setShowArchived(e.currentTarget.checked);
                }}
              />
            </section>
          </>
        )}
        {cat === 'notifiche' && (
          <>
            <section class="card block" aria-label="Notifiche">
              <h2 class="label">Notifiche</h2>
              <div class="fact-row">
                <span class={`tile${state.push === 'on' ? ' accent' : ''}`}>
                  <Icon name={state.push === 'on' ? 'bell' : 'mute'} size={19} />
                </span>
                <span class="two-lines">
                  <b>{push.title}</b>
                  <span>{push.desc}</span>
                </span>
              </div>
              {state.push === 'on' && (
                <p class="hint">
                  Una notifica dice chi ti scrive, non cosa. Con lo stato «Non disturbare» non ne arrivano; da una chat
                  silenziata arrivano solo chiamate e trilli.
                </p>
              )}
              {pushTrouble && (
                <p class="warning" role="alert">
                  {pushTrouble}
                </p>
              )}
              {state.push === 'on' && (
                <button type="button" class="wide quiet press" onClick={stopPush}>
                  Spegni le notifiche su questo telefono
                </button>
              )}
              {state.push === 'off' && (
                <button type="button" class="wide soft press" onClick={() => setAsking(true)}>
                  Attiva le notifiche
                </button>
              )}
              {(state.push === 'needs-home' || state.push === 'blocked') && (
                <button type="button" class="wide soft press" onClick={() => setAsking(true)}>
                  {state.push === 'blocked' ? 'Come sbloccarle' : 'Come averle'}
                </button>
              )}
            </section>
          </>
        )}
        {cat === 'dispositivi' && (
          <>
            <section class="card block" aria-label="Dispositivi collegati">
              <h2 class="label">Dispositivi collegati</h2>
              {devices === null && <p class="hint">Leggo l'elenco…</p>}
              {devices?.map((device) => (
                <div key={device.device_id} class="device">
                  <span class={`tile${device.current ? ' accent' : ''}`}>
                    <Icon name={isPhone(device) ? 'phone' : 'computer'} size={19} />
                  </span>
                  <span class="two-lines">
                    <b>{device.current ? 'Questo telefono' : device.name}</b>
                    <span>
                      {device.current ? `${device.name} · ` : ''}collegato {onDate(device.created_at)}
                    </span>
                  </span>
                </div>
              ))}
              <p class="hint">
                Per aggiungere un altro telefono apri Trillo sul computer: dal menu del tuo profilo, «Telefono e dispositivi».
              </p>
              {devices && devices.length > 1 && (
                <>
                  {sure && (
                    <p class="warning" role="alert">
                      Le chat spariscono da questo telefono e restano sugli altri tuoi dispositivi. Tocca ancora per
                      confermare.
                    </p>
                  )}
                  <button type="button" class="wide danger press" disabled={leaving} onClick={() => void unlink()}>
                    {leaving ? 'Scollego…' : sure ? 'Sì, scollega questo telefono' : 'Scollega questo telefono'}
                  </button>
                </>
              )}
            </section>
          </>
        )}
        {cat === 'team' && (
          <>
            <section class="card block" aria-label="Server del team">
              <div class="fact-row">
                <span class="tile">
                  <Icon name="people" size={19} />
                </span>
                <span class="two-lines">
                  <b>Server del team</b>
                  <span>{location.host}</span>
                </span>
              </div>
              <p class="hint">
                Per cambiare server o team scollega questo telefono (in «Dispositivi») e collegalo di nuovo dal computer.
              </p>
            </section>
            <section class="card people" aria-label="Altro">
              <div class="person">
                <span class="tile">
                  <Icon name="shield" size={19} />
                </span>
                <span class="two-lines">
                  <b>Cifratura end-to-end attiva</b>
                  <span>Solo chi è nella chat può leggere i messaggi</span>
                </span>
              </div>
              <a class="person press" href="/?verifica">
                <span class="tile">
                  <Icon name="phone" size={19} />
                </span>
                <span class="two-lines">
                  <b>Verifica di questo telefono</b>
                  <span>Controlla che Trillo possa girare bene qui</span>
                </span>
                <Icon name="next" size={18} />
              </a>
            </section>
          </>
        )}
        {cat === 'aggiornamento' && (
          <>
            <section class="card block" aria-label="Versione">
              <div class="fact-row">
                <span class="tile accent">
                  <Icon name="retry" size={19} />
                </span>
                <span class="two-lines">
                  <b>Trillo {VERSION}</b>
                  <span>Si aggiorna da solo</span>
                </span>
              </div>
              <p class="hint">
                Sul telefono Trillo si aggiorna da solo: ogni volta che lo riapri prende la versione più recente dal
                server del team. Non devi installare niente.
              </p>
              <button type="button" class="wide soft press" onClick={() => location.reload()}>
                Ricarica ora
              </button>
            </section>
            {(app.can || apk) && (
              <section class="card block" aria-label="App">
                <h2 class="label">App</h2>
                <div class="fact-row">
                  <span class="tile">
                    <Icon name="add_box" size={19} />
                  </span>
                  <span class="two-lines">
                    <b>Trillo come app</b>
                    <span>Con la sua icona, a tutto schermo</span>
                  </span>
                </div>
                {app.can && (
                  <button type="button" class="wide soft press" onClick={() => void install()}>
                    Installa Trillo su questo telefono
                  </button>
                )}
                {apk && (
                  <>
                    <a class={`wide ${app.can ? 'quiet' : 'soft'} press`} href="/api/v1/app/android" download="Trillo.apk">
                      Scarica l'APK ({apk.version}, {sizeLabel(apk.size)})
                    </a>
                    <p class="hint">
                      {app.can ? 'In alternativa, il file da installare a mano. ' : ''}
                      Android ti chiederà di consentire l'installazione da questo browser. L'app si apre con il browser
                      predefinito del telefono: se non è questo, lì Trillo andrà collegato di nuovo.
                    </p>
                  </>
                )}
              </section>
            )}
          </>
        )}
      </div>
      {asking && (
        <Sheet title="Notifiche" close={() => setAsking(false)}>
          <PushAsk session={session} state={state} done={() => setAsking(false)} />
        </Sheet>
      )}
    </main>
  );
}

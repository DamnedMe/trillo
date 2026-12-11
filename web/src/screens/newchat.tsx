// Starting a conversation: with one colleague, or a group with a name.

import { useState } from 'preact/hooks';

import { presenceLabel } from '../format';
import { words, type Session, type State } from '../session';
import { Avatar } from '../ui/avatar';
import { Icon } from '../ui/icons';

export function NewChat({
  session,
  state,
  back,
  open,
}: {
  session: Session;
  state: State;
  back: () => void;
  /** Shows the chat in place of this screen. */
  open: (chat: string) => void;
}) {
  const [group, setGroup] = useState(false);
  const [title, setTitle] = useState('');
  const [picked, setPicked] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const me = state.account?.user_id;
  const people = state.users.filter((user) => user.id !== me);

  const start = async (work: () => Promise<string>) => {
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      open(await work());
    } catch (failure) {
      setError(words(failure));
      setBusy(false);
    }
  };
  const toggle = (id: string) =>
    setPicked((now) => (now.includes(id) ? now.filter((other) => other !== id) : [...now, id]));
  const canCreate = group && title.trim().length > 0 && picked.length > 0 && !busy;

  return (
    <main class="app sheet pop">
      <header class="glass bar">
        <button type="button" class="icon press" aria-label="Torna alle chat" onClick={back}>
          <Icon name="back" />
        </button>
        <div class="bar-text">
          <h1 class="big">{group ? 'Nuovo gruppo' : 'Nuova chat'}</h1>
        </div>
        <div class="segmented two" role="radiogroup" aria-label="Con chi" data-at={group ? 1 : 0}>
          <span class="thumb" aria-hidden="true" />
          <button type="button" role="radio" class="press" aria-checked={!group} onClick={() => setGroup(false)}>
            Persona
          </button>
          <button type="button" role="radio" class="press" aria-checked={group} onClick={() => setGroup(true)}>
            Gruppo
          </button>
        </div>
      </header>

      <div class="scroll fade">
        {group && (
          <section class="card block">
            <label class="sr" for="nome-gruppo">
              Nome del gruppo
            </label>
            <input
              id="nome-gruppo"
              class="soft-field"
              value={title}
              onInput={(e) => setTitle(e.currentTarget.value)}
              placeholder="Nome del gruppo"
              maxLength={60}
              autocomplete="off"
              enterkeyhint="done"
            />
          </section>
        )}
        <section class="card people" aria-label="Colleghi">
          {people.length === 0 && <p class="nothing">Nel team non c'è ancora nessun altro.</p>}
          {people.map((user) => {
            const on = picked.includes(user.id);
            return (
              <button
                key={user.id}
                type="button"
                class="person press"
                data-user={user.id}
                role={group ? 'checkbox' : undefined}
                aria-checked={group ? on : undefined}
                disabled={busy}
                onClick={() => (group ? toggle(user.id) : void start(() => session.direct(user.id)))}
              >
                <Avatar id={user.id} name={user.name} size="row" presence={user.presence} />
                <span class="two-lines">
                  <b>{user.name}</b>
                  <span>{user.status ? `${presenceLabel(user.presence)} · ${user.status}` : presenceLabel(user.presence)}</span>
                </span>
                {group && (
                  <span class={`check${on ? ' on' : ''}`} aria-hidden="true">
                    {on && <Icon name="check" size={15} stroke={2.6} />}
                  </span>
                )}
              </button>
            );
          })}
        </section>
        {error && (
          <p class="warning" role="alert">
            {error}
          </p>
        )}
        {group && (
          <button
            type="button"
            class="wide primary press"
            disabled={!canCreate}
            onClick={() => void start(() => session.createGroup(title.trim(), picked))}
          >
            {busy ? 'Un momento…' : `Crea il gruppo${picked.length === 0 ? '' : picked.length === 1 ? ' · 1 persona' : ` · ${picked.length} persone`}`}
          </button>
        )}
      </div>
    </main>
  );
}

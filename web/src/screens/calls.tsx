// The calls of my chats, newest first, each with the way to call again.

import { useEffect, useState } from 'preact/hooks';

import type { Chat } from '../engine/protocol';
import { shortTime } from '../format';
import { words, type Session, type State } from '../session';
import { Avatar } from '../ui/avatar';
import { Icon } from '../ui/icons';
import { Choice, Sheet } from '../ui/sheet';
import { otherOf } from './home';

/** What is open over the list: the chats to pick from, or how to call one. */
type Over = { kind: 'pick' } | { kind: 'how'; chat: Chat };

export function CallList({ session, state }: { session: Session; state: State }) {
  const [over, setOver] = useState<Over | null>(null);
  const [failure, setFailure] = useState('');
  useEffect(() => {
    session.loadCalls().catch(() => setFailure('Non riesco a leggere le chiamate: riprova tra un momento.'));
  }, [session]);

  const me = state.account?.user_id;
  const chatOf = (id: string) => state.chats.find((chat) => chat.id === id);
  const callable = state.chats.filter((chat) => chat.active);
  const start = (chat: Chat, video: boolean) => {
    setOver(null);
    setFailure('');
    session.enterCall(chat.id, video, true).catch((error) => setFailure(words(error)));
  };
  const calls = (state.calls ?? []).filter((call) => chatOf(call.chat_id));

  return (
    <section class="card panel pop" aria-label="Chiamate">
      <header class="panel-head">
        <h2>Chiamate</h2>
        <span class="count" />
        <button
          type="button"
          class="icon soft press"
          aria-label="Nuova chiamata"
          disabled={callable.length === 0}
          onClick={() => setOver({ kind: 'pick' })}
        >
          <Icon name="plus" size={20} />
        </button>
      </header>
      <div class="list fade">
        {calls.map((call) => {
          const chat = chatOf(call.chat_id)!;
          const other = otherOf(chat, state);
          const mine = call.sender === me;
          const who = mine ? 'Tu' : (session.user(call.sender)?.name.split(/\s+/u)[0] ?? 'Qualcuno');
          const what = call.video ? 'Videochiamata' : 'Chiamata';
          return (
            <div key={call.id} class="chat-row call-row">
              <Avatar id={other?.id ?? chat.id} name={chat.title} size="row" presence={other?.presence} />
              <span class="chat-row-text">
                <span class="chat-row-top">
                  <b>{chat.title}</b>
                  <time>{shortTime(call.at)}</time>
                </span>
                <span class="chat-row-bottom">
                  <span class="preview call-way">
                    <Icon name={mine ? 'outgoing' : 'incoming'} size={14} stroke={2.4} />
                    {chat.kind === 'direct' ? (mine ? `${what} fatta` : `${what} ricevuta`) : `${what} · ${who}`}
                  </span>
                </span>
              </span>
              <button
                type="button"
                class="icon soft press"
                aria-label={`Chiama ${chat.title}`}
                disabled={!chat.active}
                onClick={() => setOver({ kind: 'how', chat })}
              >
                <Icon name="call" size={18} />
              </button>
            </div>
          );
        })}
        {state.calls !== null && calls.length === 0 && !failure && (
          <p class="nothing">Ancora nessuna chiamata. Tocca il più qui sopra per chiamare qualcuno.</p>
        )}
        {failure && (
          <p class="nothing" role="alert">
            {failure}
          </p>
        )}
        {calls.length > 0 && <p class="hint tip">Per entrare in una chiamata già iniziata, tocca «Entra» nella sua chat.</p>}
      </div>

      {over?.kind === 'pick' && (
        <Sheet title="Chi vuoi chiamare" close={() => setOver(null)}>
          <div class="sheet-head">
            <h2>Chi vuoi chiamare?</h2>
          </div>
          <div class="sheet-list">
            {callable.map((chat) => {
              const other = otherOf(chat, state);
              return (
                <button key={chat.id} type="button" class="chat-row press" onClick={() => setOver({ kind: 'how', chat })}>
                  <Avatar id={other?.id ?? chat.id} name={chat.title} size="row" presence={other?.presence} />
                  <span class="chat-row-text">
                    <span class="chat-row-top">
                      <b>{chat.title}</b>
                    </span>
                  </span>
                </button>
              );
            })}
          </div>
        </Sheet>
      )}
      {over?.kind === 'how' && (
        <Sheet title={`Chiama ${over.chat.title}`} close={() => setOver(null)}>
          <div class="sheet-head">
            <h2>{over.chat.title}</h2>
          </div>
          <div class="choices">
            <Choice icon={<Icon name="call" size={20} />} label="Chiamata" onClick={() => start(over.chat, false)} />
            <Choice icon={<Icon name="video" size={20} />} label="Videochiamata" onClick={() => start(over.chat, true)} />
          </div>
        </Sheet>
      )}
    </section>
  );
}

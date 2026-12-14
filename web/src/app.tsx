// Trillo on the phone: which screen is showing.

import { useEffect, useState } from 'preact/hooks';

import { Calls } from './screens/call';
import { Conversation } from './screens/chat';
import { Home, type Tab } from './screens/home';
import { NewChat } from './screens/newchat';
import { type Category, Settings } from './screens/settings';
import { Arriving, Broken, Starting, Welcome } from './screens/welcome';
import type { Session, State } from './session';

export type Route = { name: 'home' } | { name: 'chat'; id: string } | { name: 'new' } | { name: 'settings'; cat?: Category };

const HOME: Route = { name: 'home' };

function isRoute(value: unknown): value is Route {
  return typeof value === 'object' && value !== null && typeof (value as { name?: unknown }).name === 'string';
}

/** The session's picture, drawn again whenever it changes. */
function useSession(session: Session): State {
  const [, redraw] = useState(0);
  useEffect(() => session.subscribe(() => redraw((n) => n + 1)), [session]);
  return session.state;
}

export function App({
  session,
  linkCode,
  homeFirst,
  openChat,
}: {
  session: Session;
  linkCode: string | null;
  /** An iPhone with Trillo in a browser tab: it goes on the Home Screen first. */
  homeFirst: boolean;
  /** The chat of the notification that opened Trillo, if one did. */
  openChat: string | null;
}) {
  const state = useSession(session);
  const [route, setRoute] = useState<Route>(HOME);
  const [tab, setTab] = useState<Tab>('chat');
  const [wanted, setWanted] = useState<string | null>(openChat);

  // Each screen above the home is one step of the browser's history, so
  // that the phone's own "back" (the button, or the swipe from the edge)
  // does what the arrow on screen does.
  useEffect(() => {
    history.replaceState(null, '');
    const onPop = (e: PopStateEvent) => setRoute(isRoute(e.state) ? e.state : HOME);
    addEventListener('popstate', onPop);
    return () => removeEventListener('popstate', onPop);
  }, []);

  const go = (next: Route, replace = false) => {
    if (replace) history.replaceState(next, '');
    else history.pushState(next, '');
    // The conversation is the session's from the very tap: what the person
    // types in it at once must not find it still closed.
    if (next.name === 'chat') session.openChat(next.id).catch(() => history.back());
    setRoute(next);
  };
  const back = () => history.back();

  const ready = state.phase === 'ready';
  const chat = route.name === 'chat' ? route.id : null;
  // The same when the phone's own "back" or "forward" changes the screen.
  useEffect(() => {
    if (!ready) return;
    if (chat) session.openChat(chat).catch(() => history.back());
    else session.closeChat();
  }, [ready, chat, session]);

  // A notification tapped while Trillo is open: the service worker says
  // which chat it was about.
  useEffect(() => {
    if (!('serviceWorker' in navigator)) return;
    const onMessage = (e: MessageEvent) => {
      const told = e.data as { trillo?: unknown; chat?: unknown } | null;
      if (told?.trillo === 'open' && typeof told.chat === 'string') setWanted(told.chat);
    };
    navigator.serviceWorker.addEventListener('message', onMessage);
    return () => navigator.serviceWorker.removeEventListener('message', onMessage);
  }, []);

  // The chat a notification was about opens as soon as this phone has it
  // (a brand new one arrives a moment after Trillo starts).
  const known = wanted !== null && state.chats.some((c) => c.id === wanted && c.active);
  useEffect(() => {
    if (!ready || !wanted || !known) return;
    setWanted(null);
    if (route.name === 'chat' && route.id === wanted) return;
    // From the home it is one step forward; from anywhere else it takes
    // that screen's place, so that "back" still leads home.
    go({ name: 'chat', id: wanted }, route.name !== 'home');
    setTab('chat');
  }, [ready, wanted, known]);

  if (state.phase === 'starting') return <Starting />;
  if (state.phase === 'broken') return <Broken broken={state.broken!} />;
  if (state.phase === 'welcome') return <Welcome session={session} linkCode={linkCode} homeFirst={homeFirst} />;
  if (state.phase === 'history') return <Arriving session={session} />;

  let screen;
  switch (route.name) {
    case 'chat':
      screen = <Conversation session={session} state={state} chatId={route.id} back={back} />;
      break;
    case 'new':
      screen = <NewChat session={session} state={state} back={back} open={(id) => go({ name: 'chat', id }, true)} />;
      break;
    case 'settings':
      screen = <Settings session={session} state={state} back={back} go={go} cat={route.cat} />;
      break;
    case 'home':
      screen = <Home session={session} state={state} tab={tab} onTab={setTab} go={go} />;
      break;
  }
  return (
    <>
      {screen}
      <Calls session={session} state={state} />
    </>
  );
}

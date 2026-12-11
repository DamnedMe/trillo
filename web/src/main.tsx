import { render } from 'preact';

import { App } from './app';
import { Diagnosis } from './diagnosis';
import { EngineClient } from './engine/client';
import { startIconHere, wasTried } from './home';
import { watchInstall } from './install';
import { isIos, isStandalone } from './push';
import { Session } from './session';
import { followPhone } from './theme';
import { fitToScreen } from './viewport';
import './style.css';

const engine = new EngineClient();
const asked = new URLSearchParams(location.search);

// For the automatic tests only (`tests/`): with `?prova` in the address
// the page hands them the engine. It gives a script nothing that a script
// running in this page could not already build for itself.
if (asked.has('prova')) {
  (globalThis as { trilloProva?: EngineClient }).trilloProva = engine;
}

followPhone();
watchInstall();
const root = document.getElementById('app')!;

if (asked.has('verifica')) {
  // "Verifica del telefono": the check of the phone, with no account open.
  render(<Diagnosis engine={engine} />, root);
} else {
  // The computer's QR code carries the link request after `#collega=`. The
  // part after `#` never reaches the server; it is taken off the address
  // at once, so that it is not kept in the history or shared by mistake.
  const carried = /^#collega=(.+)$/.exec(location.hash)?.[1] ?? null;
  // An iPhone that has Trillo in a browser tab puts it on the Home Screen
  // first (see `home.ts`): there the code stays on the address, because
  // the icon starts from it.
  const homeFirst = isIos() && !isStandalone();
  if (homeFirst && carried) startIconHere(carried);
  else if (location.hash) history.replaceState(null, '', location.pathname + location.search);
  // An icon started from a code brings it along at every launch.
  const link = carried && !wasTried(carried) ? carried : null;

  document.documentElement.classList.add('in-app');
  fitToScreen();
  // A notification opens Trillo at `/?chat=…`: the chat is noted, and the
  // address goes back to plain, so that a reload does not open it again.
  const chat = asked.get('chat');
  if (chat) history.replaceState(null, '', `/${homeFirst ? location.hash : ''}`);

  const session = new Session(engine);
  render(<App session={session} linkCode={link} homeFirst={homeFirst} openChat={chat} />, root);
  // With `?prova` the tests drive the engine themselves.
  if (!asked.has('prova')) void session.start();
}

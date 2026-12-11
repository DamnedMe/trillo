import { render } from 'preact';

import { App } from './app';
import { Diagnosis } from './diagnosis';
import { EngineClient } from './engine/client';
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
const root = document.getElementById('app')!;

if (asked.has('verifica')) {
  // "Verifica del telefono": the check of the phone, with no account open.
  render(<Diagnosis engine={engine} />, root);
} else {
  // The computer's QR code carries the link request after `#collega=`. The
  // part after `#` never reaches the server; it is taken off the address
  // at once, so that it is not kept in the history or shared by mistake.
  const link = /^#collega=(.+)$/.exec(location.hash)?.[1] ?? null;
  if (location.hash) history.replaceState(null, '', location.pathname + location.search);

  document.documentElement.classList.add('in-app');
  fitToScreen();
  const session = new Session(engine);
  render(<App session={session} linkCode={link} />, root);
  // With `?prova` the tests drive the engine themselves.
  if (!asked.has('prova')) void session.start();
}

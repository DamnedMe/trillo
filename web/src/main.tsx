import { render } from 'preact';

import { Diagnosis } from './diagnosis';
import { EngineClient } from './engine/client';
import './style.css';

const engine = new EngineClient();

// For the automatic tests only (`tests/`): with `?prova` in the address
// the page hands them the engine. It gives a script nothing that a script
// running in this page could not already build for itself.
if (new URLSearchParams(location.search).has('prova')) {
  (globalThis as { trilloProva?: EngineClient }).trilloProva = engine;
}

render(<Diagnosis engine={engine} />, document.getElementById('app')!);

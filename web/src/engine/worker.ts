/// <reference lib="webworker" />
// The worker that hosts Trillo's engine.
//
// The engine blocks while it works (network, SQLite), exactly as on the
// desktop, where it has a thread of its own. Here it has this worker, so
// the page never freezes. The worker also owns the live connection: when
// the server says "something new", it syncs and tells the page.

import init, { Engine, selftest, start } from './pkg/trillo_web.js';
import wasmUrl from './pkg/trillo_web_bg.wasm?url';
import type { Notice, Reply, Request, StartFailure, Started, Update } from './protocol';

declare const self: DedicatedWorkerGlobalScope;

/** Only one tab may hold the archive: SQLite's files are opened exclusively. */
const LOCK = 'trillo-engine';
const PING_EVERY_MS = 30_000;
const RETRY_FIRST_MS = 1_000;
const RETRY_MAX_MS = 60_000;

class StartError extends Error {
  constructor(
    readonly failure: StartFailure,
    message: string,
  ) {
    super(message);
  }
}

let engine: Engine | undefined;

function holdLock(): Promise<boolean> {
  if (!('locks' in navigator)) return Promise.resolve(true);
  return new Promise((resolve) => {
    void navigator.locks.request(LOCK, { ifAvailable: true }, (lock) => {
      resolve(lock !== null);
      // Kept until the worker ends.
      return lock ? new Promise<void>(() => {}) : undefined;
    });
  });
}

const booted: Promise<Started> = (async () => {
  if (!(await holdLock())) {
    throw new StartError('busy', 'Trillo è già aperto in un\'altra scheda di questo browser.');
  }
  const t0 = performance.now();
  try {
    await init({ module_or_path: wasmUrl });
  } catch (e) {
    throw new StartError('wasm', String(e));
  }
  const t1 = performance.now();
  try {
    await start();
  } catch (e) {
    throw new StartError('storage', String(e));
  }
  engine = new Engine();
  return { wasmMs: Math.round(t1 - t0), storageMs: Math.round(performance.now() - t1) };
})();
// Reported to whoever asks; not an unhandled rejection in the meantime.
booted.catch(() => {});

function post(message: Reply | Notice): void {
  self.postMessage(message);
}

// ---- the live connection -------------------------------------------------

let socket: WebSocket | undefined;
let retryMs = RETRY_FIRST_MS;
let pinger: ReturnType<typeof setInterval> | undefined;

function sync(): void {
  if (!engine) return;
  const answer = JSON.parse(engine.call('{"cmd":"sync"}')) as { ok: boolean; value?: Update[] };
  if (answer.ok && answer.value && answer.value.length > 0) {
    post({ event: 'updates', updates: answer.value });
  }
}

function connect(): void {
  if (socket || !engine) return;
  let url: string | undefined;
  try {
    url = engine.socket_url();
  } catch {
    // No ticket without the server: same patience as for a dropped line.
    setTimeout(connect, retryMs);
    retryMs = Math.min(retryMs * 2, RETRY_MAX_MS);
    return;
  }
  if (!url) return;
  const ws = new WebSocket(url);
  socket = ws;
  ws.onopen = () => {
    retryMs = RETRY_FIRST_MS;
    post({ event: 'live', connected: true });
    pinger = setInterval(() => ws.send('ping'), PING_EVERY_MS);
    // Events may have been missed while the line was down.
    sync();
  };
  ws.onmessage = (e) => {
    if (e.data !== 'pong') sync();
  };
  ws.onclose = () => {
    clearInterval(pinger);
    socket = undefined;
    post({ event: 'live', connected: false });
    setTimeout(connect, retryMs);
    retryMs = Math.min(retryMs * 2, RETRY_MAX_MS);
  };
}

// ---- requests from the page ---------------------------------------------

self.onmessage = async (e: MessageEvent<Request>) => {
  const request = e.data;
  try {
    const started = await booted;
    switch (request.kind) {
      case 'start':
        post({ id: request.id, ok: true, value: started });
        break;
      case 'selftest':
        post({ id: request.id, ok: true, value: JSON.parse(selftest(request.server)) });
        break;
      case 'call': {
        const answer = JSON.parse(engine!.call(JSON.stringify(request.command))) as
          | { ok: true; value: unknown }
          | { ok: false; error: string; status?: number };
        post({ id: request.id, ...answer });
        // With an account in hand, listen for what is new.
        if (answer.ok && ['open', 'register', 'link_collect'].includes(request.command.cmd)) {
          connect();
        }
        break;
      }
    }
  } catch (err) {
    post({
      id: request.id,
      ok: false,
      error: err instanceof Error ? err.message : String(err),
      failure: err instanceof StartError ? err.failure : undefined,
    });
  }
};

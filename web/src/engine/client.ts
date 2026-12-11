// The page's handle on the engine: every call is a message to the worker
// and a promise for its answer.

import type {
  CommandName,
  Commands,
  FetchName,
  Fetches,
  Notice,
  Reply,
  Request,
  SelfTest,
  StartFailure,
  Started,
  UploadName,
  Uploads,
} from './protocol';

/** The engine refused or failed; `message` is in words for the person. */
export class EngineError extends Error {
  constructor(
    message: string,
    /** The server's status code, when the server refused. */
    readonly status?: number,
    /** Set when the engine could not start at all. */
    readonly failure?: StartFailure,
  ) {
    super(message);
  }
}

type Pending = { resolve: (value: unknown) => void; reject: (error: EngineError) => void };

// Omit<…, 'id'> that keeps the union's members apart.
type WithoutId<T> = T extends unknown ? Omit<T, 'id'> : never;

export class EngineClient {
  private readonly worker: Worker;
  private readonly pending = new Map<number, Pending>();
  private nextId = 1;
  private readonly listeners = new Set<(notice: Notice) => void>();

  constructor() {
    this.worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'trillo-engine' });
    this.worker.onmessage = (e: MessageEvent<Reply | Notice>) => {
      const message = e.data;
      if ('event' in message) {
        for (const listener of this.listeners) listener(message);
        return;
      }
      const waiting = this.pending.get(message.id);
      if (!waiting) return;
      this.pending.delete(message.id);
      if (message.ok) waiting.resolve(message.value);
      else waiting.reject(new EngineError(message.error, message.status, message.failure));
    };
    this.worker.onerror = (e) => {
      // The worker itself could not load: nothing will ever answer.
      const error = new EngineError(e.message || 'il motore di Trillo non si è avviato', undefined, 'wasm');
      for (const waiting of this.pending.values()) waiting.reject(error);
      this.pending.clear();
    };
  }

  private ask(request: WithoutId<Request>, transfer: Transferable[] = []): Promise<unknown> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.worker.postMessage({ id, ...request }, transfer);
    });
  }

  /** Waits for the engine to be ready and says how long it took. */
  start(): Promise<Started> {
    return this.ask({ kind: 'start' }) as Promise<Started>;
  }

  /** Runs the engine's self-test; with `server`, also reaches that server. */
  selftest(server?: string): Promise<SelfTest> {
    return this.ask({ kind: 'selftest', server }) as Promise<SelfTest>;
  }

  /** Runs one command of the engine. */
  call<N extends CommandName>(cmd: N, args?: Commands[N]['args']): Promise<Commands[N]['value']> {
    return this.ask({ kind: 'call', command: { cmd, ...args } }) as Promise<Commands[N]['value']>;
  }

  /**
   * Runs a command that travels with bytes; answers the id of the message
   * it sent. The engine gets a copy: `data` stays good for another try.
   */
  upload<N extends UploadName>(cmd: N, args: Uploads[N], data: ArrayBuffer): Promise<string> {
    const copy = data.slice(0);
    return this.ask({ kind: 'upload', command: { cmd, ...args }, data: copy }, [copy]) as Promise<string>;
  }

  /** Runs a command that answers with bytes. */
  bytes<N extends FetchName>(cmd: N, args: Fetches[N]): Promise<ArrayBuffer> {
    return this.ask({ kind: 'bytes', command: { cmd, ...args } }) as Promise<ArrayBuffer>;
  }

  /**
   * Opens or closes the engine's live connection to the server. Closed
   * (Trillo is not on screen), the server reaches this phone with
   * notifications; opened again, the engine catches up at once.
   */
  listenLive(on: boolean): Promise<void> {
    return this.ask({ kind: 'live', on }) as Promise<void>;
  }

  /** Stops the engine for good: its files are closed and let go. */
  stop(): void {
    this.worker.terminate();
    const error = new EngineError('il motore di Trillo è stato fermato');
    for (const waiting of this.pending.values()) waiting.reject(error);
    this.pending.clear();
  }

  /** Hears what the engine has to say by itself (updates, connection). */
  listen(listener: (notice: Notice) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
}

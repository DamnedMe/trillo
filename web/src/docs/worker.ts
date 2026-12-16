/// <reference lib="webworker" />
// The document reader: PDF pages drawn by the same Rust code as the
// desktop (crates/trillo-docs), as a small WebAssembly file of its own that
// is only fetched when a PDF is opened. One worker per open document: when
// the reader closes it is ended, and a PDF that breaks it breaks nothing else.

import init, { Pdf } from './pkg/trillo_docs.js';
import wasmUrl from './pkg/trillo_docs_bg.wasm?url';

declare const self: DedicatedWorkerGlobalScope;

export type DocRequest =
  | { kind: 'open'; bytes: ArrayBuffer }
  | { kind: 'draw'; page: number; width: number }
  // No longer wanted: scrolled past before they were drawn.
  | { kind: 'forget'; pages: number[] };

export type DocReply =
  | { kind: 'opened'; sizes: number[] }
  | { kind: 'failed'; message: string }
  | { kind: 'page'; page: number; width: number; height: number; asked: number; pixels: ArrayBuffer };

let pdf: Pdf | undefined;
const ready = init({ module_or_path: wasmUrl });

// Pages asked while others were being drawn: only the latest wish for each.
const queue = new Map<number, number>();
let busy = false;

function reply(message: DocReply, transfer: Transferable[] = []): void {
  self.postMessage(message, transfer);
}

function drain(): void {
  if (busy || !pdf) return;
  const next = queue.entries().next();
  if (next.done) return;
  const [page, width] = next.value;
  queue.delete(page);
  busy = true;
  try {
    const drawn = pdf.draw(page, width);
    if (drawn) {
      const pixels = drawn.take();
      const { width: w, height: h } = drawn;
      drawn.free();
      reply({ kind: 'page', page, width: w, height: h, asked: width, pixels: pixels.buffer as ArrayBuffer }, [
        pixels.buffer as ArrayBuffer,
      ]);
    }
  } finally {
    busy = false;
  }
  // Let newer wishes in before the next page.
  setTimeout(drain, 0);
}

self.onmessage = async (event: MessageEvent<DocRequest>) => {
  const message = event.data;
  if (message.kind === 'open') {
    try {
      await ready;
      pdf = new Pdf(new Uint8Array(message.bytes));
      reply({ kind: 'opened', sizes: Array.from(pdf.sizes()) });
    } catch (e) {
      reply({ kind: 'failed', message: e instanceof Error ? e.message : String(e) });
    }
  } else if (message.kind === 'draw') {
    queue.set(message.page, message.width);
    drain();
  } else {
    for (const page of message.pages) queue.delete(page);
  }
};

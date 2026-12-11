// Files, pictures and voice messages: their bytes come from the engine,
// decrypted, and the page holds them as addresses of its own.

import type { EngineClient } from './engine/client';
import type { FileRef } from './engine/protocol';

/** The largest file the server takes (`MAX_BLOB_SIZE` in trillo-protocol). */
export const LARGEST_FILE = 50 * 1024 * 1024 - 64;
/** Pictures up to this size show by themselves; larger ones wait for a tap. */
export const LARGEST_SHOWN = 12 * 1024 * 1024;

// The kinds a browser draws in an <img> without running anything. SVG is
// not among them: opened by its address it could carry a script.
const PICTURES = ['image/png', 'image/jpeg', 'image/gif', 'image/webp'];

export function isPicture(file: FileRef): boolean {
  return PICTURES.includes(file.mime ?? '');
}

const oneDecimal = new Intl.NumberFormat('it-IT', { maximumFractionDigits: 1 });

/** "340 kB", "1,2 MB". */
export function sizeLabel(bytes: number): string {
  if (bytes < 1000) return `${bytes} byte`;
  if (bytes < 1_000_000) return `${Math.round(bytes / 1000)} kB`;
  return `${oneDecimal.format(bytes / 1_000_000)} MB`;
}

/** "0:24". */
export function durationLabel(ms: number): string {
  const seconds = Math.max(Math.round(ms / 1000), 0);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
}

/** How much the page keeps in memory before it lets the oldest files go. */
const KEPT_BYTES = 150 * 1024 * 1024;

export class Media {
  // By kind and blob, oldest first: asked once, kept while there is room.
  private readonly kept = new Map<string, { url: Promise<string>; bytes: number }>();

  constructor(private readonly engine: EngineClient) {}

  /** An address of this page for the file; a voice message comes as WAV. */
  url(file: FileRef, as: 'file' | 'voice' = 'file'): Promise<string> {
    const key = `${as}:${file.blob}`;
    const known = this.kept.get(key);
    if (known) {
      // Asked for again: it is the newest once more.
      this.kept.delete(key);
      this.kept.set(key, known);
      return known.url;
    }
    // Whatever a colleague sent is never given a kind the browser would
    // open as a page of Trillo's own.
    const type = as === 'voice' ? 'audio/wav' : isPicture(file) ? file.mime! : 'application/octet-stream';
    const url = this.engine.bytes(as, { file }).then((bytes) => {
      const entry = this.kept.get(key);
      if (entry) entry.bytes = bytes.byteLength;
      this.makeRoom(key);
      return URL.createObjectURL(new Blob([bytes], { type }));
    });
    // A failure is not remembered: the next tap tries again.
    url.catch(() => this.kept.delete(key));
    this.kept.set(key, { url, bytes: 0 });
    return url;
  }

  /** Lets the oldest files go while the page holds too much; never `keep`. */
  private makeRoom(keep: string): void {
    let total = 0;
    for (const entry of this.kept.values()) total += entry.bytes;
    for (const [key, entry] of this.kept) {
      if (total <= KEPT_BYTES) break;
      if (key === keep || entry.bytes === 0) continue;
      this.kept.delete(key);
      total -= entry.bytes;
      // A picture already on screen stays drawn; asked for again, it is fetched again.
      void entry.url.then((url) => URL.revokeObjectURL(url));
    }
  }

  /** Hands the file to the phone: its downloads, or the app that opens it. */
  async save(file: FileRef): Promise<void> {
    const link = document.createElement('a');
    link.href = await this.url(file);
    link.download = file.name || 'file';
    document.body.append(link);
    link.click();
    link.remove();
  }
}

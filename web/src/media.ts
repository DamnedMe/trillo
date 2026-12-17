// Files, pictures and voice messages: their bytes come from the engine,
// decrypted, and the page holds them as addresses of its own.

import type { EngineClient } from './engine/client';
import type { FileRef } from './engine/protocol';

/** The largest file the server takes (`MAX_BLOB_SIZE` in trillo-protocol). */
export const LARGEST_FILE = 50 * 1024 * 1024 - 64;
/** Where files too big for Trillo go (free, no account, up to 50 GB). */
export const SWISS_TRANSFER = 'https://www.swisstransfer.com/';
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

  /**
   * An address for a colleague's profile photo. Only a JPEG or a PNG is
   * drawn: anything else is refused, whatever it claims to be.
   */
  photo(avatar: string): Promise<string> {
    const key = `photo:${avatar}`;
    const known = this.kept.get(key);
    if (known) return known.url;
    const url = this.engine.bytes('photo', { avatar }).then((bytes) => {
      const head = new Uint8Array(bytes.slice(0, 4));
      const type =
        head[0] === 0xff && head[1] === 0xd8
          ? 'image/jpeg'
          : head[0] === 0x89 && head[1] === 0x50 && head[2] === 0x4e && head[3] === 0x47
            ? 'image/png'
            : null;
      if (!type) throw new Error('non è una foto');
      const entry = this.kept.get(key);
      if (entry) entry.bytes = bytes.byteLength;
      return URL.createObjectURL(new Blob([bytes], { type }));
    });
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

  /**
   * The bytes of a document to read on screen. Not kept: the reader holds
   * them while it is open, and a document is read rather than glanced at.
   */
  document(file: FileRef): Promise<ArrayBuffer> {
    return this.engine.bytes('file', { file });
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

/** The side of the profile photo that is sent: sharp at twice its largest size on screen. */
export const PHOTO_SIDE = 256;
/** The most a profile photo may weigh (`MAX_PHOTO_SIZE` in trillo-protocol). */
const LARGEST_PHOTO = 512 * 1024;

/**
 * Cuts the middle square out of a picture the person picked and shrinks it
 * to a small JPEG, the way the desktop app does.
 */
export async function squarePhoto(picked: Blob): Promise<ArrayBuffer> {
  const bitmap = await createImageBitmap(picked).catch(() => {
    throw new Error('non è una foto che il telefono sa aprire');
  });
  const side = Math.min(bitmap.width, bitmap.height);
  const out = Math.min(side, PHOTO_SIDE);
  const canvas = document.createElement('canvas');
  canvas.width = out;
  canvas.height = out;
  const paint = canvas.getContext('2d')!;
  // JPEG has no transparency: a see-through background becomes white.
  paint.fillStyle = '#ffffff';
  paint.fillRect(0, 0, out, out);
  paint.imageSmoothingQuality = 'high';
  paint.drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, out, out);
  bitmap.close();
  for (const quality of [0.88, 0.75, 0.6]) {
    const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, 'image/jpeg', quality));
    if (blob && blob.size <= LARGEST_PHOTO) return blob.arrayBuffer();
  }
  throw new Error('la foto è troppo grande');
}

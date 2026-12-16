// The page's handle on one open PDF: a worker of its own (see worker.ts).

import type { DocReply, DocRequest } from './worker';

export type DrawnPage = { page: number; width: number; height: number; asked: number; pixels: ArrayBuffer };

/** One character of a page: its text, its box as shares of the page, and
 *  what comes before it when copied (0 nothing, 1 a space, 2 a new line). */
export type PageCharacter = { text: string; left: number; top: number; right: number; bottom: number; gap: number };

export class PdfReader {
  private readonly worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module' });
  private opened?: { resolve: (sizes: [number, number][]) => void; reject: (error: Error) => void };

  /** Every page drawn, as it comes. */
  onPage: (page: DrawnPage) => void = () => {};
  /** The text of each page, as it comes (with its first drawing, or asked). */
  onWords: (page: number, characters: PageCharacter[]) => void = () => {};

  constructor() {
    this.worker.onmessage = (event: MessageEvent<DocReply>) => {
      const reply = event.data;
      if (reply.kind === 'opened') {
        const sizes: [number, number][] = [];
        for (let i = 0; i + 1 < reply.sizes.length; i += 2) sizes.push([reply.sizes[i]!, reply.sizes[i + 1]!]);
        this.opened?.resolve(sizes);
      } else if (reply.kind === 'failed') {
        this.opened?.reject(new Error(reply.message));
      } else if (reply.kind === 'words') {
        const characters: PageCharacter[] = reply.texts.map((text, i) => ({
          text,
          left: reply.boxes[i * 4]!,
          top: reply.boxes[i * 4 + 1]!,
          right: reply.boxes[i * 4 + 2]!,
          bottom: reply.boxes[i * 4 + 3]!,
          gap: reply.gaps[i]!,
        }));
        this.onWords(reply.page, characters);
      } else {
        this.onPage(reply);
      }
    };
    // The reader itself broke (a file it could not cope with, or no memory).
    this.worker.onerror = () => {
      this.opened?.reject(new Error('Questo PDF non si può leggere qui: salvalo per aprirlo.'));
      this.onPage = () => {};
    };
  }

  /** Opens the PDF: each page's width and height, in points. */
  open(bytes: ArrayBuffer): Promise<[number, number][]> {
    return new Promise((resolve, reject) => {
      this.opened = { resolve, reject };
      this.send({ kind: 'open', bytes }, [bytes]);
    });
  }

  draw(page: number, width: number): void {
    this.send({ kind: 'draw', page, width });
  }

  words(page: number): void {
    this.send({ kind: 'words', page });
  }

  forget(pages: number[]): void {
    if (pages.length > 0) this.send({ kind: 'forget', pages });
  }

  close(): void {
    this.worker.terminate();
  }

  private send(message: DocRequest, transfer: Transferable[] = []): void {
    this.worker.postMessage(message, transfer);
  }
}

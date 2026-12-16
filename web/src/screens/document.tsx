// A document someone sent, read on the whole screen without saving it: a
// PDF page by page, or a text file. The same black backdrop and bar as the
// photo viewer; the pages are sheets of paper on it, as on the desktop.

import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';

import { type DocumentKind, ending, pageText, readTable, readText, type Table, tsv } from '../docs/kind';
import type { DrawnPage, PageCharacter, PdfReader } from '../docs/reader';
import type { FileRef } from '../engine/protocol';
import { sizeLabel } from '../media';
import type { Session } from '../session';
import { useBackToClose } from '../ui/hooks';
import { Icon } from '../ui/icons';

/** The widest a page is shown at the screen's width (as on the desktop). */
const FIT_MAX = 860;
/** Space left and right of the pages, above the first and between them. */
const SIDES = 24;
const GAP = 12;
/** Zoom steps, as a share of the screen's width (as on the desktop). */
const ZOOMS = [0.5, 0.75, 1, 1.25, 1.5, 2, 3];
const FIT = 2;

function share(zoom: number): number {
  return ZOOMS[zoom] ?? 1;
}

const count = new Intl.NumberFormat('it-IT');

function plural(n: number, one: string, many: string): string {
  return n === 1 ? `1 ${one}` : `${count.format(n)} ${many}`;
}

export function DocumentViewer({
  file,
  kind,
  session,
  close,
}: {
  file: FileRef;
  kind: Exclude<DocumentKind, 'other'>;
  session: Session;
  close: () => void;
}) {
  useBackToClose(close);
  const [note, setNote] = useState('Apertura…');
  const [info, setInfo] = useState(sizeLabel(file.size));
  const [text, setText] = useState<string | null>(null);
  const [table, setTable] = useState<Table | null>(null);
  const [sizes, setSizes] = useState<[number, number][]>([]);
  const [fit, setFit] = useState(0);
  const [zoom, setZoom] = useState(FIT);
  const [where, setWhere] = useState('');
  const scroller = useRef<HTMLDivElement>(null);
  const reader = useRef<PdfReader | null>(null);
  const canvases = useRef(new Map<number, HTMLCanvasElement>());
  // The width in pixels each page holds a drawing at, and those asked for.
  const drawn = useRef(new Map<number, number>());
  const asked = useRef(new Map<number, number>());
  // The text of the pages read so far, laid invisibly over them so that it
  // can be selected (with the mouse, or a long press on the phone).
  const [words, setWords] = useState<Map<number, PageCharacter[]>>(new Map());
  const wordsNow = useRef(words);
  wordsNow.current = words;
  const [copied, setCopied] = useState('');

  const width = Math.round(fit * share(zoom));
  const tops: [number, number][] = [];
  {
    let top = GAP;
    for (const [w, h] of sizes) {
      const height = Math.round((width * h) / w);
      tops.push([top, height]);
      top += height + GAP;
    }
  }
  const latest = useRef({ tops, width });
  latest.current = { tops, width };

  // The file, from the engine (decrypted, in memory only).
  useEffect(() => {
    let wanted = true;
    session.media
      .document(file)
      .then(async (bytes) => {
        if (!wanted) return;
        if (kind === 'text') {
          const read = readText(bytes);
          const found = readTable(file, read.text);
          if (found) {
            setInfo(
              `${ending(file.name).toUpperCase() || 'CSV'} · ${plural(found.rows.length, 'riga', 'righe')} · ${plural(found.header.length, 'colonna', 'colonne')} · ${sizeLabel(file.size)}`,
            );
            setTable(found);
            setNote('');
            return;
          }
          const lines = read.text === '' ? 0 : read.text.split('\n').length - (read.text.endsWith('\n') ? 1 : 0);
          const label = ['txt', 'text', ''].includes(ending(file.name)) ? 'Testo' : ending(file.name).toUpperCase();
          setInfo(`${label} · ${plural(lines, 'riga', 'righe')} · ${sizeLabel(file.size)}`);
          setText(read.cut ? `${read.text}\n…\n\nMostro solo l'inizio: salva il file per leggerlo tutto.` : read.text);
          setNote(read.text.trim() === '' ? 'Il file è vuoto.' : '');
          return;
        }
        const { PdfReader } = await import('../docs/reader');
        if (!wanted) return;
        const pdf = new PdfReader();
        reader.current = pdf;
        pdf.onPage = (page) => paint(page);
        pdf.onWords = (page, characters) => setWords((had) => new Map(had).set(page, characters));
        const found = await pdf.open(bytes);
        if (!wanted) return;
        setInfo(`PDF · ${plural(found.length, 'pagina', 'pagine')} · ${sizeLabel(file.size)}`);
        setSizes(found);
        setNote('');
      })
      .catch((e: unknown) => {
        if (!wanted) return;
        setNote(
          e instanceof Error && e.message.startsWith('Questo PDF')
            ? e.message
            : 'Il documento non si è potuto scaricare: controlla la connessione e riprova.',
        );
      });
    return () => {
      wanted = false;
      reader.current?.close();
      reader.current = null;
    };
  }, [file.blob]);

  // The space for the pages.
  useLayoutEffect(() => {
    const box = scroller.current;
    if (!box) return;
    const measure = () => setFit(Math.max(200, Math.min(box.clientWidth - 2 * SIDES, FIT_MAX)));
    measure();
    const watch = new ResizeObserver(measure);
    watch.observe(box);
    return () => watch.disconnect();
  }, []);

  function paint(page: DrawnPage): void {
    if (asked.current.get(page.page) !== page.asked) return;
    asked.current.delete(page.page);
    const canvas = canvases.current.get(page.page);
    if (!canvas) return;
    canvas.width = page.width;
    canvas.height = page.height;
    canvas
      .getContext('2d')
      ?.putImageData(new ImageData(new Uint8ClampedArray(page.pixels), page.width, page.height), 0, 0);
    drawn.current.set(page.page, page.asked);
  }

  /** Asks for the pages on screen and next to it, and lets the far ones go. */
  function drawVisible(): void {
    const box = scroller.current;
    const pdf = reader.current;
    const { tops, width } = latest.current;
    if (!box || !pdf || tops.length === 0 || width === 0) return;
    const top = box.scrollTop;
    const height = box.clientHeight || 1;
    const pixels = Math.round(width * Math.min(window.devicePixelRatio || 1, 3));
    const near = (at: [number, number] | undefined) => !!at && at[0] + at[1] >= top - height && at[0] <= top + 3 * height;
    const kept = (at: [number, number] | undefined) =>
      !!at && at[0] + at[1] >= top - 3 * height && at[0] <= top + 5 * height;
    // The page that fills most of the screen (the first, on a tie).
    let current = 0;
    let best = 0;
    tops.forEach(([t, h], i) => {
      const shown = Math.min(t + h, top + height) - Math.max(t, top);
      if (shown > best + 0.5) [current, best] = [i, shown];
    });
    setWhere(`Pagina ${current + 1} di ${tops.length}`);
    const order = tops.map((_, i) => i).filter((i) => near(tops[i]));
    order.sort((a, b) => Math.abs(a - current) - Math.abs(b - current));
    pdf.forget([...asked.current.keys()].filter((i) => !near(tops[i])));
    for (const i of [...asked.current.keys()]) if (!near(tops[i])) asked.current.delete(i);
    for (const i of order) {
      const had = drawn.current.get(i);
      if ((had !== undefined && Math.abs(had - pixels) * 10 < pixels) || asked.current.get(i) === pixels) continue;
      asked.current.set(i, pixels);
      pdf.draw(i, pixels);
    }
    for (const [i] of drawn.current) {
      if (kept(tops[i])) continue;
      drawn.current.delete(i);
      const canvas = canvases.current.get(i);
      if (canvas) {
        canvas.width = 0;
        canvas.height = 0;
      }
    }
  }

  useEffect(drawVisible, [sizes, width]);

  /** The selection in the document, or all of its text. */
  async function copy(): Promise<void> {
    const selection = window.getSelection();
    const box = scroller.current;
    let chosen =
      selection && box && !selection.isCollapsed && box.contains(selection.anchorNode) ? selection.toString() : '';
    if (!chosen) {
      if (text !== null) chosen = text;
      else if (table) chosen = tsv([table.header, ...table.rows]);
      else if (reader.current && sizes.length > 0) {
        // Every page's text: those not read yet are asked for.
        for (let i = 0; i < sizes.length; i++) if (!wordsNow.current.has(i)) reader.current.words(i);
        for (let tries = 0; tries < 100 && wordsNow.current.size < sizes.length; tries++) {
          await new Promise((resolve) => setTimeout(resolve, 50));
        }
        chosen = sizes
          .map((_, i) => pageText(wordsNow.current.get(i) ?? []))
          .filter((t) => t.trim() !== '')
          .join('\n\n');
      }
    }
    if (chosen.trim() === '') {
      flash('Questo documento non ha testo da copiare (forse è una scansione)');
      return;
    }
    try {
      await navigator.clipboard.writeText(chosen);
      flash(selection && !selection.isCollapsed ? 'Selezione copiata' : 'Testo copiato');
    } catch {
      flash('Non sono riuscito a copiare il testo');
    }
  }

  const flashTimer = useRef(0);
  function flash(message: string): void {
    setCopied(message);
    clearTimeout(flashTimer.current);
    flashTimer.current = window.setTimeout(() => setCopied(''), 2500);
  }

  const zoomTo = (next: number) => {
    const box = scroller.current;
    if (!box || next === zoom) return;
    const top = box.scrollTop * (share(next) / share(zoom));
    setZoom(next);
    // The same spot stays at the top of the screen, once the pages are resized.
    requestAnimationFrame(() => {
      box.scrollTop = top;
      box.scrollLeft = Math.max(0, (box.scrollWidth - box.clientWidth) / 2);
    });
  };

  return (
    <div class="viewer doc-viewer fade-in" role="dialog" aria-modal="true" aria-label={file.name}>
      <div class="doc-scroll" ref={scroller} onScroll={drawVisible}>
        {kind === 'pdf' && sizes.length > 0 && (
          <div class="doc-pages" style={{ width: `${width + 2 * SIDES}px` }}>
            {tops.map(([, h], i) => (
              <div key={i} class="doc-page" style={{ width: `${width}px`, height: `${h}px` }}>
                <span aria-hidden="true">Pagina {i + 1}</span>
                <canvas
                  ref={(canvas) => {
                    if (canvas) canvases.current.set(i, canvas);
                    else canvases.current.delete(i);
                  }}
                  role="img"
                  aria-label={`Pagina ${i + 1}`}
                />
                {words.has(i) && <TextLayer characters={words.get(i)!} height={h} />}
              </div>
            ))}
          </div>
        )}
        {table && (
          <div class="doc-table-box">
          <div class="doc-table-wrap">
            <table class="doc-table">
              <thead>
                <tr>
                  {table.header.map((cell, i) => (
                    <th key={i} class={table.numeric[i] ? 'num' : undefined}>
                      {cell}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {table.rows.map((row, r) => (
                  <tr key={r}>
                    {row.map((cell, i) => (
                      <td key={i} class={table.numeric[i] ? 'num' : undefined}>
                        {cell}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
            {table.cut && (
              <p class="doc-table-note">
                Mostro le prime {count.format(table.rows.length)} righe: salva il file per vederlo tutto.
              </p>
            )}
          </div>
          </div>
        )}
        {kind === 'text' && text && <pre class={`doc-text${ending(file.name) === 'txt' || ending(file.name) === 'md' ? '' : ' mono'}`}>{text}</pre>}
      </div>
      <div class="viewer-bar">
        <button type="button" class="icon press" aria-label="Chiudi il documento" onClick={close}>
          <Icon name="close" />
        </button>
        <span class="doc-title">
          <b>{file.name}</b>
          <small>{info}</small>
        </span>
        {!note && (
          <button type="button" class="icon press" aria-label="Copia il testo" onClick={() => void copy()}>
            <Icon name="copy" />
          </button>
        )}
        <button
          type="button"
          class="icon press"
          aria-label="Scarica il documento"
          onClick={() => session.media.save(file).catch(() => setNote('Il documento non si è potuto scaricare.'))}
        >
          <Icon name="download" />
        </button>
      </div>
      {kind === 'pdf' && sizes.length > 0 && (
        <div class="doc-pill">
          <span class="doc-where">{where}</span>
          <i />
          <button type="button" class="press" aria-label="Riduci" disabled={zoom === 0} onClick={() => zoomTo(zoom - 1)}>
            <Icon name="minus" size={16} />
          </button>
          <button type="button" class="press doc-zoom" aria-label="Adatta allo schermo" onClick={() => zoomTo(FIT)}>
            {Math.round(share(zoom) * 100)}%
          </button>
          <button
            type="button"
            class="press"
            aria-label="Ingrandisci"
            disabled={zoom === ZOOMS.length - 1}
            onClick={() => zoomTo(zoom + 1)}
          >
            <Icon name="plus" size={16} />
          </button>
        </div>
      )}
      {note && <div class="doc-note">{note}</div>}
      {copied && (
        <div class="doc-copied fade-in" role="status">
          {copied}
        </div>
      )}
    </div>
  );
}

/** A page's text, invisible, each character over its place on the drawing:
 *  what the person selects is this text. Spaces and line breaks sit between
 *  the characters so that a copy reads as the page does. */
function TextLayer({ characters, height }: { characters: PageCharacter[]; height: number }) {
  return (
    <div class="doc-words">
      {characters.map((c, i) => [
        i === 0 ? null : c.gap === 2 ? <br key={`b${i}`} /> : c.gap === 1 ? ' ' : null,
        <span
          key={i}
          style={{
            left: `${c.left * 100}%`,
            top: `${c.top * 100}%`,
            width: `${(c.right - c.left) * 100}%`,
            height: `${(c.bottom - c.top) * 100}%`,
            fontSize: `${(c.bottom - c.top) * height * 0.82}px`,
          }}
        >
          {c.text}
        </span>,
      ])}
    </div>
  );
}

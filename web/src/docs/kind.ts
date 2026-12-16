// Which files open in the reader instead of being saved: the same rules as
// the desktop (`kind` in crates/trillo-docs/src/lib.rs).

import type { FileRef } from '../engine/protocol';

export type DocumentKind = 'pdf' | 'text' | 'other';

/** Read as plain text, whatever type they were sent with (as `TEXT_ENDINGS`
 * in crates/trillo-docs). HTML and SVG among them: shown as text, never run. */
const TEXT_ENDINGS = [
  'txt', 'text', 'md', 'markdown', 'csv', 'tsv', 'log', 'json', 'xml', 'yaml', 'yml', 'toml',
  'ini', 'cfg', 'conf', 'env', 'properties', 'sql', 'html', 'htm', 'css', 'svg', 'js', 'mjs',
  'ts', 'tsx', 'jsx', 'rs', 'py', 'java', 'kt', 'c', 'h', 'cpp', 'hpp', 'cs', 'go', 'rb',
  'php', 'sh', 'bat', 'ps1', 'swift', 'dart', 'lua', 'r', 'tex', 'srt', 'vtt', 'diff', 'patch',
];

export function ending(name: string): string {
  const dot = name.lastIndexOf('.');
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : '';
}

export function documentKind(file: FileRef): DocumentKind {
  const mime = (file.mime ?? '').toLowerCase();
  const end = ending(file.name);
  if (mime === 'application/pdf' || end === 'pdf') return 'pdf';
  if (mime.startsWith('text/') || TEXT_ENDINGS.includes(end)) return 'text';
  return 'other';
}

/** The most text shown (`MAX_TEXT` in crates/trillo-docs). */
export const MAX_TEXT = 512 * 1024;

/**
 * Reads a text file as the desktop does: UTF-8, UTF-16 with its mark, or
 * else the Windows Western encoding of older Italian files. `cut` when it
 * was longer than {@link MAX_TEXT}.
 */
export function readText(bytes: ArrayBuffer): { text: string; cut: boolean } {
  const head = new Uint8Array(bytes, 0, Math.min(bytes.byteLength, 3));
  let text: string;
  if (head[0] === 0xff && head[1] === 0xfe) text = new TextDecoder('utf-16le').decode(bytes.slice(2));
  else if (head[0] === 0xfe && head[1] === 0xff) text = new TextDecoder('utf-16be').decode(bytes.slice(2));
  else {
    try {
      // The decoder drops a UTF-8 mark by itself.
      text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
    } catch {
      text = new TextDecoder('windows-1252').decode(bytes);
    }
  }
  text = text.replace(/\r\n?/g, '\n');
  if (text.length <= MAX_TEXT) return { text, cut: false };
  return { text: text.slice(0, MAX_TEXT), cut: true };
}

/** The most rows and columns a table shows (`MAX_ROWS`, `MAX_COLUMNS` in crates/trillo-docs). */
const MAX_ROWS = 1000;
const MAX_COLUMNS = 60;

export type Table = { header: string[]; rows: string[][]; numeric: boolean[]; cut: boolean };

/**
 * A CSV or TSV file as a table, read as the desktop does (`table` in
 * crates/trillo-docs): `;`, `,` or a tab between cells, picked by the first
 * line; quotes around cells, `""` for a quote; the first row is the header.
 * `null` when it is not one: it shows as text.
 */
export function readTable(file: FileRef, text: string): Table | null {
  const end = ending(file.name);
  const mime = (file.mime ?? '').toLowerCase();
  const tsv = end === 'tsv' || mime === 'text/tab-separated-values';
  if (!tsv && end !== 'csv' && mime !== 'text/csv') return null;
  const first = text.split('\n', 1)[0] ?? '';
  let separator = '\t';
  if (!tsv) {
    const counts = [';', ',', '\t'].map((c) => [c, first.split(c).length - 1] as const);
    const best = counts.reduce((a, b) => (b[1] > a[1] ? b : a));
    if (best[1] === 0) return null;
    separator = best[0];
  }
  const rows = parse(text, separator);
  while (rows.length && rows[rows.length - 1]!.every((c) => c.trim() === '')) rows.pop();
  const header = rows.shift();
  if (!header) return null;
  const columns = Math.max(header.length, ...rows.map((r) => r.length));
  if (columns < 2) return null;
  const shown = Math.min(columns, MAX_COLUMNS);
  const cut = rows.length > MAX_ROWS || columns > MAX_COLUMNS;
  const fit = (row: string[]) => Array.from({ length: shown }, (_, i) => row[i] ?? '');
  const body = rows.slice(0, MAX_ROWS).map(fit);
  const numeric = Array.from({ length: shown }, (_, c) => {
    const cells = body.map((r) => r[c]!.trim()).filter((v) => v !== '');
    return cells.length > 0 && cells.every(looksNumeric);
  });
  return { header: fit(header), rows: body, numeric, cut };
}

function parse(text: string, separator: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = '';
  let quoted = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i]!;
    if (quoted) {
      if (c === '"' && text[i + 1] === '"') {
        cell += '"';
        i++;
      } else if (c === '"') quoted = false;
      else cell += c;
    } else if (c === '"' && cell.trim() === '') {
      cell = '';
      quoted = true;
    } else if (c === separator) {
      row.push(cell);
      cell = '';
    } else if (c === '\n') {
      row.push(cell);
      rows.push(row);
      row = [];
      cell = '';
      // The rest is counted as cut, not read.
      if (rows.length > MAX_ROWS + 1) {
        rows.push([]);
        return rows;
      }
    } else cell += c;
  }
  if (cell !== '' || row.length) {
    row.push(cell);
    rows.push(row);
  }
  return rows;
}

/** "1.234,50", "-12", "€ 2.600", "45%", "15/12/2026". */
function looksNumeric(cell: string): boolean {
  const core = cell.replace(/^[€$£+\- ]+/, '').replace(/[%€ ]+$/, '');
  return /^[0-9][0-9.,/\-: ]*$/.test(core);
}

/** Cells copied from a table, as spreadsheets paste them (as `tsv` in
 *  crates/trillo-docs): a tab between cells, a line per row, a cell holding
 *  a tab, a line break or a quote quoted, its quotes doubled. */
export function tsv(rows: string[][]): string {
  const cell = (c: string) => (/[\t\n"]/.test(c) ? `"${c.replaceAll('"', '""')}"` : c);
  return rows.map((row) => row.map(cell).join('\t')).join('\n');
}

/** A page's text as copied: its characters with the spaces and line breaks
 *  between them (as `Words::copy` in crates/trillo-docs). */
export function pageText(characters: { text: string; gap: number }[]): string {
  const joined = characters.map((c, i) => (i === 0 ? '' : c.gap === 1 ? ' ' : c.gap === 2 ? '\n' : '') + c.text).join('');
  // A line's last glyph is often a space: drop it, as the PC does.
  return joined.replace(/ +\n/g, '\n').replace(/ +$/, '');
}

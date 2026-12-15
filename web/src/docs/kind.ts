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

/**
 * Links in a message: the same rules as the computer
 * (`crates/trillo-protocol/src/links.rs`), so a link is a link everywhere.
 */

/** A link found in a text: where it is, and the address to open. */
export interface Found {
  start: number;
  end: number;
  url: string;
}

/** Endings that make a bare `name.ending/…` a link without `https://`. */
const ENDINGS = new Set(
  (
    'com it org net io app dev eu co uk de fr es ch at be nl info me ai tv gov edu ly gg xyz cloud ' +
    'tech news page site online store shop blog studio design link live us ca sm va pt pl se no dk fi ie gr'
  ).split(' '),
);

const LEAD = /^[(<"'«[“]+/;
const TAIL = /[.,;:!?>"'»\]”]+$/;

/** Every link in `text`, in order. Positions count UTF-16 units, as strings do. */
export function findLinks(text: string): Found[] {
  const out: Found[] = [];
  const words = /\S+/g;
  for (let m = words.exec(text); m; m = words.exec(text)) {
    const lead = m[0].match(LEAD)?.[0].length ?? 0;
    let core = m[0].slice(lead);
    for (;;) {
      let trimmed = core.replace(TAIL, '');
      if (trimmed.endsWith(')')) {
        const opened = (trimmed.match(/\(/g) ?? []).length;
        const closed = (trimmed.match(/\)/g) ?? []).length;
        if (opened < closed) trimmed = trimmed.slice(0, -1);
      }
      if (trimmed.length === core.length) break;
      core = trimmed;
    }
    const url = address(core);
    if (url) out.push({ start: m.index + lead, end: m.index + lead + core.length, url });
  }
  return out;
}

/** The first link in `text`, the one that gets a preview. */
export function firstLink(text: string): string | null {
  return findLinks(text)[0]?.url ?? null;
}

function address(word: string): string | null {
  const lower = word.toLowerCase();
  const explicit = lower.startsWith('https://') || lower.startsWith('http://');
  const rest = explicit ? word.slice(word.indexOf('://') + 3) : word;
  const url = explicit ? word : `https://${word}`;
  const authority = rest.split(/[/?#]/)[0] ?? '';
  if (!authority || authority.includes('@')) return null;
  const colon = authority.lastIndexOf(':');
  const host = colon > 0 && /^\d+$/.test(authority.slice(colon + 1)) ? authority.slice(0, colon) : authority;
  const labels = host.split('.');
  if (labels.length < 2) return null;
  if (!labels.every((l) => l && !l.startsWith('-') && !l.endsWith('-') && /^[\p{L}\p{N}-]+$/u.test(l))) return null;
  const ending = labels[labels.length - 1]!.toLowerCase();
  if (!/^\p{L}{2,}$/u.test(ending)) return null;
  if (!explicit && !lower.startsWith('www.') && !ENDINGS.has(ending)) return null;
  return url;
}

/** The domain of an address, without `www.`. */
export function domainOf(url: string): string {
  const rest = url.includes('://') ? url.slice(url.indexOf('://') + 3) : url;
  const host = rest.split(/[/?#:]/)[0] ?? '';
  return (host.startsWith('www.') ? host.slice(4) : host).toLowerCase();
}

/** Only web addresses open from a message. */
export function openable(url: string): boolean {
  return /^https?:\/\/\S+$/i.test(url);
}

/** The page's picture made small (at most 720 pixels a side), as a JPEG. */
export async function smallPicture(base64: string, mime: string): Promise<ArrayBuffer | null> {
  try {
    const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes], { type: mime || 'image/jpeg' }));
    if (bitmap.width < 32 || bitmap.height < 32) return null;
    const scale = Math.min(1, 720 / Math.max(bitmap.width, bitmap.height));
    const width = Math.round(bitmap.width * scale);
    const height = Math.round(bitmap.height * scale);
    const canvas = new OffscreenCanvas(width, height);
    const context = canvas.getContext('2d');
    if (!context) return null;
    context.drawImage(bitmap, 0, 0, width, height);
    bitmap.close();
    const blob = await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.82 });
    return await blob.arrayBuffer();
  } catch {
    return null;
  }
}

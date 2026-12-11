// Trillo on an iPhone's Home Screen.
//
// An iPhone gives a web app notifications only when it is opened from its
// own icon, and keeps what that icon stores (the chats, the keys) apart
// from Safari's. So on an iPhone the phone is linked from the icon, not
// from the Safari tab the QR code opens, and the link code has to get
// from one to the other. Two ways, the second for when the first fails:
//
// 1. the icon is made to start from the very address of the QR code
//    ([`startIconHere`]);
// 2. the person copies the code in Safari and pastes it in the app.

/** Remembers the last link code tried: an icon made from a QR code's
 * address starts from that code at every launch, long after it was used. */
const TRIED = 'trillo-codice-provato';

/** A short fingerprint: enough to tell a code from the next, and of no
 * use to who reads it (the code itself is a secret while it lasts). */
function fingerprint(code: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < code.length; i++) {
    hash ^= code.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(16);
}

export function wasTried(code: string): boolean {
  try {
    return localStorage.getItem(TRIED) === fingerprint(code);
  } catch {
    return false;
  }
}

export function markTried(code: string): void {
  try {
    localStorage.setItem(TRIED, fingerprint(code));
  } catch {
    // No storage: the worst is a "this code is no longer good" at a later start.
  }
}

/** The link code inside what a person pasted: the QR code's whole address, or the code alone. */
export function codeIn(text: string): string | null {
  const pasted = text.trim();
  const inAddress = /#collega=([^\s#]+)/.exec(pasted)?.[1];
  if (inAddress) return inAddress;
  return /^[\w.~-]{20,}$/.test(pasted) ? pasted : null;
}

/** The address a QR code carries for `code`, as the computer writes it. */
export function linkAddress(code: string): string {
  return `${location.origin}/#collega=${code}`;
}

/**
 * Makes "Add to Home Screen" start the icon from this link code: the page
 * swaps its manifest for one whose starting address is the QR code's. The
 * code stays in the part after `#`, which is never sent to the server.
 * (A browser that does not take such a manifest falls back on the page's
 * own address, which carries the same code.)
 */
export function startIconHere(code: string): void {
  const link = document.querySelector<HTMLLinkElement>('link[rel="manifest"]');
  if (!link) return;
  const origin = location.origin;
  const manifest = {
    name: 'Trillo',
    short_name: 'Trillo',
    lang: 'it',
    id: `${origin}/`,
    start_url: linkAddress(code),
    scope: `${origin}/`,
    display: 'standalone',
    background_color: '#E9ECF5',
    theme_color: '#E9ECF5',
    icons: [
      { src: `${origin}/icone/192.png`, sizes: '192x192', type: 'image/png' },
      { src: `${origin}/icone/512.png`, sizes: '512x512', type: 'image/png' },
    ],
  };
  link.href = `data:application/manifest+json,${encodeURIComponent(JSON.stringify(manifest))}`;
}

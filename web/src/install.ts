// Trillo as an app on an Android phone, installed by the browser itself.
//
// Chrome and its relatives say when a page can be installed
// (`beforeinstallprompt`) and let the page ask at a moment of its own: the
// phone then builds a real app around the page, with its icon and its
// notifications, and keeps it up to date. Nothing to download, nothing to
// sign. An iPhone never says so: there the person adds the icon by hand
// (see `home.ts`).

import { useEffect, useState } from 'preact/hooks';

import { isStandalone } from './push';

/** What the browser hands over when the page can be installed. */
interface Offer extends Event {
  prompt(): Promise<unknown>;
  userChoice: Promise<{ outcome: 'accepted' | 'dismissed' }>;
}

const LATER = 'trillo-installa-dopo';

let offer: Offer | null = null;
const watchers = new Set<() => void>();
const tell = () => watchers.forEach((watcher) => watcher());

/** Starts listening: once, as early as the page can (the browser says it once). */
export function watchInstall(): void {
  window.addEventListener('beforeinstallprompt', (event) => {
    // The page asks from its own button, not the browser from a bar.
    event.preventDefault();
    offer = event as Offer;
    tell();
  });
  window.addEventListener('appinstalled', () => {
    offer = null;
    tell();
  });
}

/**
 * Shows the browser's own question. True if the person said yes. The
 * browser answers only to a tap, and an offer is good for one question.
 */
export async function install(): Promise<boolean> {
  const asked = offer;
  if (!asked) return false;
  offer = null;
  try {
    await asked.prompt();
    const { outcome } = await asked.userChoice;
    return outcome === 'accepted';
  } catch {
    return false;
  } finally {
    tell();
  }
}

/** The person said no to the widget of the home: it does not come back by itself. */
export function installLater(): void {
  try {
    localStorage.setItem(LATER, '1');
  } catch {
    // No storage: the widget returns at the next visit.
  }
  tell();
}

function saidLater(): boolean {
  try {
    return localStorage.getItem(LATER) === '1';
  } catch {
    return false;
  }
}

/** Whether this phone can install Trillo now, and whether the home may say so. */
export function useInstall(): { can: boolean; later: boolean } {
  // Already opened as an app: there is nothing to install.
  const read = () => ({ can: offer !== null && !isStandalone(), later: saidLater() });
  const [now, setNow] = useState(read);
  useEffect(() => {
    const watcher = () => setNow(read());
    watchers.add(watcher);
    // What happened between the first drawing and this line.
    watcher();
    return () => {
      watchers.delete(watcher);
    };
  }, []);
  return now;
}

/** The Android app the server hands out, for who prefers a file to install. */
export interface Apk {
  version: string;
  size: number;
}

/**
 * Asks the server whether it has an Android app to download: only on an
 * Android phone that has Trillo in a browser tab. Null until known, and
 * when there is none.
 */
export function useApk(): Apk | null {
  const [apk, setApk] = useState<Apk | null>(null);
  useEffect(() => {
    if (!/Android/.test(navigator.userAgent) || isStandalone()) return;
    let gone = false;
    fetch('/api/v1/app')
      .then((res) => (res.ok ? (res.json() as Promise<{ android?: Apk | null }>) : null))
      .then((info) => {
        if (!gone && info?.android) setApk(info.android);
      })
      .catch(() => {
        // Offline, or an older server: no download to offer.
      });
    return () => {
      gone = true;
    };
  }, []);
  return apk;
}

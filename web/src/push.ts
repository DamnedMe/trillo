// Notifications on this phone (web push).
//
// With Trillo closed, the server reaches the phone through the browser's
// push service: it sends who wrote and in which conversation, sealed for
// this browser alone, and never the text, which it cannot read. Here: can
// this phone have them, the person's yes, and the subscription that tells
// the server where to send.

import type { EngineClient } from './engine/client';

export type PushStatus =
  /** Not known yet. */
  | 'checking'
  /** This browser cannot receive notifications. */
  | 'unsupported'
  /** An iPhone that has Trillo in a browser tab: only the icon on the Home Screen can. */
  | 'needs-home'
  /** The person told the phone not to allow them: only the phone's settings undo that. */
  | 'blocked'
  | 'off'
  | 'on';

/** iPhone and iPad (which says it is a Mac, but has a touch screen). */
export function isIos(): boolean {
  return /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
}

/** Opened from its icon, full screen, rather than in a browser tab. */
export function isStandalone(): boolean {
  return (
    (navigator as { standalone?: boolean }).standalone === true || matchMedia('(display-mode: standalone)').matches
  );
}

function supported(): boolean {
  return 'serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window;
}

function fromBase64Url(text: string): Uint8Array<ArrayBuffer> {
  const padded = text.replace(/-/g, '+').replace(/_/g, '/').padEnd(Math.ceil(text.length / 4) * 4, '=');
  return Uint8Array.from(atob(padded), (c) => c.charCodeAt(0));
}

function sameBytes(a: ArrayBuffer | null | undefined, b: Uint8Array): boolean {
  if (!a || a.byteLength !== b.length) return false;
  const bytes = new Uint8Array(a);
  return bytes.every((byte, i) => byte === b[i]);
}

export class Push {
  status: PushStatus = 'checking';
  private registration: ServiceWorkerRegistration | null = null;
  /** The server's key, fetched ahead: the person's tap must not wait for it. */
  private key: Uint8Array<ArrayBuffer> | null = null;
  private started = false;

  constructor(
    private readonly engine: EngineClient,
    private readonly changed: () => void,
  ) {}

  private set(status: PushStatus): void {
    if (status === this.status) return;
    this.status = status;
    this.changed();
  }

  /**
   * Called once an account is open: finds out where this phone stands,
   * and if notifications are on, tells the server again where to send
   * (the browser may have changed the address since).
   */
  async start(): Promise<void> {
    if (this.started) return;
    this.started = true;
    if (!supported()) {
      // An iPhone can, but only from the icon on the Home Screen.
      this.set(isIos() && !isStandalone() ? 'needs-home' : 'unsupported');
      return;
    }
    try {
      this.registration = await navigator.serviceWorker.register('/sw.js', { scope: '/' });
    } catch {
      this.set('unsupported');
      return;
    }
    if (Notification.permission === 'denied') {
      this.set('blocked');
      return;
    }
    void this.fetchKey();
    const subscription = await this.registration.pushManager.getSubscription().catch(() => null);
    if (Notification.permission !== 'granted' || !subscription) {
      this.set('off');
      return;
    }
    this.set('on');
    // Without a line now, the next start says it again.
    await this.tell(subscription).catch(() => {});
  }

  private async fetchKey(): Promise<Uint8Array<ArrayBuffer> | null> {
    if (!this.key) {
      try {
        this.key = fromBase64Url(await this.engine.call('push_key'));
      } catch {
        return null;
      }
    }
    return this.key;
  }

  private async tell(subscription: PushSubscription): Promise<void> {
    const json = subscription.toJSON();
    const p256dh = json.keys?.p256dh;
    const auth = json.keys?.auth;
    if (!json.endpoint || !p256dh || !auth) throw new Error('il browser non ha dato un indirizzo per le notifiche');
    await this.engine.call('push_subscribe', { endpoint: json.endpoint, p256dh, auth });
  }

  /**
   * Asks the person, then subscribes. To be called from a tap: browsers
   * show the question only then. Throws, in words for the person, if the
   * phone or the server would not.
   */
  async enable(): Promise<void> {
    const registration = this.registration;
    if (!registration) throw new Error('questo telefono non può ricevere notifiche');
    // First thing in the tap, before anything that waits.
    const answer = await Notification.requestPermission();
    if (answer === 'denied') {
      this.set('blocked');
      return;
    }
    if (answer !== 'granted') return;
    const key = await this.fetchKey();
    if (!key) throw new Error('il server non risponde: riprova tra poco');
    await navigator.serviceWorker.ready;
    let subscription = await registration.pushManager.getSubscription();
    // Made for another server key (the server's archive was started anew):
    // the push service would refuse what this server sends.
    if (subscription && !sameBytes(subscription.options.applicationServerKey, key)) {
      await subscription.unsubscribe();
      subscription = null;
    }
    subscription ??= await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
    await this.tell(subscription);
    this.set('on');
  }

  /** No more notifications on this phone, until asked again. */
  async disable(): Promise<void> {
    const subscription = await this.registration?.pushManager.getSubscription().catch(() => null);
    await this.engine.call('push_unsubscribe');
    await subscription?.unsubscribe().catch(() => {});
    if (this.status === 'on') this.set('off');
  }

  /** After a chat was silenced or not any more: the server keeps the list. */
  async refresh(): Promise<void> {
    if (this.status !== 'on') return;
    const subscription = await this.registration?.pushManager.getSubscription().catch(() => null);
    if (subscription) await this.tell(subscription).catch(() => {});
  }

  /** The phone forgets its subscription (the account is leaving it). */
  async forget(): Promise<void> {
    const subscription = await this.registration?.pushManager.getSubscription().catch(() => null);
    await subscription?.unsubscribe().catch(() => {});
  }

  /**
   * A notification made here, for what arrives while Trillo is open but
   * not on screen (in a call, the connection stays up and the server
   * sends none). Here the text can be shown: it never leaves the phone.
   */
  async show(title: string, body: string, chat: string, about: 'message' | 'trillo' | 'call'): Promise<void> {
    if (this.status !== 'on' || !this.registration) return;
    await this.registration
      .showNotification(title, {
        body,
        tag: `${about}:${chat}`,
        lang: 'it',
        icon: '/icone/192.png',
        badge: '/icone/segno-96.png',
        data: { navigate: `/?chat=${encodeURIComponent(chat)}`, chat },
      })
      .catch(() => {});
  }
}

/** The number on Trillo's icon: chats with something unread. */
export function setBadge(count: number): void {
  const nav = navigator as { setAppBadge?: (n: number) => Promise<void>; clearAppBadge?: () => Promise<void> };
  if (count > 0) void nav.setAppBadge?.(count).catch(() => {});
  else void nav.clearAppBadge?.().catch(() => {});
}

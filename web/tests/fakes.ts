import type { BrowserContext } from '@playwright/test';

/** What a browser gives the app when it subscribes to notifications. */
export interface Subscription {
  endpoint: string;
  p256dh: string;
  auth: string;
}

/** A subscription whose keys nobody holds: for tests that only need the app to have one. */
export const SOME_SUBSCRIPTION: Subscription = {
  // The Trillo server of the tests takes an address on this machine
  // (TRILLO_PUSH_LOCAL=1); nothing listens on this one.
  endpoint: 'http://127.0.0.1:9/nessuno',
  // The example keys of RFC 8291.
  p256dh: 'BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4',
  auth: 'BTBZMqHH6r4Tts7J_aSIgg',
};

/**
 * Makes the pages of `context` answer the app's request to subscribe with
 * `given`: the real thing would ask the browser maker's push service, out
 * of reach from a test. The context needs the `notifications` permission.
 * `window.fakePush.asked` is the server key the app subscribed for.
 */
export async function fakeSubscription(context: BrowserContext, given: Subscription): Promise<void> {
  await context.addInitScript((given) => {
    if (!('PushManager' in window)) return;
    const bytes = (text: string) =>
      Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0)).buffer;
    const state = window as unknown as { fakePush: { asked: string | null; active: boolean } };
    state.fakePush = { asked: null, active: sessionStorage.getItem('fake-push') === '1' };
    let key: ArrayBuffer | null = null;
    const made = () => ({
      endpoint: given.endpoint,
      expirationTime: null,
      options: { userVisibleOnly: true, applicationServerKey: key },
      getKey: (which: string) => bytes(which === 'auth' ? given.auth : given.p256dh),
      toJSON: () => ({ endpoint: given.endpoint, expirationTime: null, keys: { p256dh: given.p256dh, auth: given.auth } }),
      unsubscribe: async () => {
        state.fakePush.active = false;
        sessionStorage.removeItem('fake-push');
        return true;
      },
    });
    PushManager.prototype.subscribe = async function (options) {
      const asked = new Uint8Array(options!.applicationServerKey as ArrayBuffer);
      key = asked.buffer.slice(asked.byteOffset, asked.byteOffset + asked.byteLength);
      state.fakePush.asked = btoa(String.fromCharCode(...asked)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
      state.fakePush.active = true;
      sessionStorage.setItem('fake-push', '1');
      return made() as unknown as PushSubscription;
    };
    PushManager.prototype.getSubscription = async function () {
      return state.fakePush.active ? (made() as unknown as PushSubscription) : null;
    };
  }, given);
}

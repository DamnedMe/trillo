// Trillo's service worker: shows the notifications the server sends while
// the app is closed, and opens the right conversation when one is tapped.
//
// It keeps no copy of the app: every start loads Trillo from its server,
// as before. And it reads no message: a notification says who wrote and
// in which conversation, which is all the server knows.
//
// The server writes each notification in the format browsers can show by
// themselves ("declarative web push"). A browser that does shows it
// without running this file; for the others, this file reads the same
// fields.

self.addEventListener('install', () => {
  // Nothing to prepare: take over from an older version at once.
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(self.clients.claim());
});

/** The notification inside a push message, or a plain one if it cannot be read. */
function shown(event) {
  try {
    const message = event.data ? event.data.json() : null;
    const told = message && message.web_push === 8030 ? message.notification : null;
    if (told && typeof told.title === 'string' && told.title) return told;
  } catch (error) {
    // Not JSON: the plain one below.
  }
  return { title: 'Trillo', body: 'Hai una novità', navigate: '/', tag: 'trillo' };
}

/** An address of this app only, whatever a message says. */
function inside(address) {
  try {
    const url = new URL(address || '/', self.location.origin);
    if (url.origin === self.location.origin) return url.href;
  } catch (error) {
    // Not an address.
  }
  return self.location.origin + '/';
}

self.addEventListener('push', (event) => {
  const told = shown(event);
  const data = told.data && typeof told.data === 'object' ? told.data : {};
  // Always shown: a phone that receives a push and shows nothing takes
  // the permission away (Safari), or shows a warning of its own (Chrome).
  event.waitUntil(
    self.registration.showNotification(String(told.title).slice(0, 120), {
      body: typeof told.body === 'string' ? told.body.slice(0, 300) : '',
      tag: typeof told.tag === 'string' ? told.tag : undefined,
      renotify: typeof told.tag === 'string' && told.renotify === true,
      requireInteraction: told.requireInteraction === true,
      lang: 'it',
      icon: '/icone/192.png',
      badge: '/icone/segno-96.png',
      data: { navigate: inside(told.navigate), chat: typeof data.chat === 'string' ? data.chat : null },
    }),
  );
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const data = event.notification.data || {};
  event.waitUntil(
    (async () => {
      const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      const open = windows.find((client) => new URL(client.url).origin === self.location.origin);
      if (open) {
        // Trillo is open already: bring it up and tell it which chat.
        open.postMessage({ trillo: 'open', chat: data.chat || null });
        await open.focus();
        return;
      }
      await self.clients.openWindow(inside(data.navigate));
    })(),
  );
});

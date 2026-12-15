import { createECDH, createDecipheriv, createPublicKey, hkdfSync, randomBytes, verify } from 'node:crypto';
import { createServer, type IncomingHttpHeaders, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';

import { expect, test, type Browser, type Page } from '@playwright/test';

import { secret } from './computer';
import { fakeSubscription } from './fakes';

// Notifications, from the tap in the settings to what a push service
// receives. The test plays the push service itself: a small server on
// this machine, which the Trillo server accepts only when started with
// TRILLO_PUSH_LOCAL=1 (see tests/README.md). A real push service, and a
// real phone showing the notification with Trillo closed, no test here
// can reach.

interface Pushed {
  path: string;
  headers: IncomingHttpHeaders;
  body: Buffer;
}

/** A push service of this test's own: keeps what it is sent, answers as told. */
class PushService {
  readonly got: Pushed[] = [];
  /** What the next requests are answered with. */
  status = 201;
  private readonly server: Server;

  private constructor(server: Server) {
    this.server = server;
  }

  static async start(): Promise<PushService> {
    let service: PushService;
    const server = createServer((req, res) => {
      const parts: Buffer[] = [];
      req.on('data', (part: Buffer) => parts.push(part));
      req.on('end', () => {
        service.got.push({ path: req.url ?? '', headers: req.headers, body: Buffer.concat(parts) });
        res.statusCode = service.status;
        res.end();
      });
    });
    service = new PushService(server);
    await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
    return service;
  }

  get origin(): string {
    return `http://127.0.0.1:${(this.server.address() as AddressInfo).port}`;
  }

  /** The next notification, or nothing if none comes in `ms`. */
  async next(after: number, ms = 10_000): Promise<Pushed | null> {
    const until = Date.now() + ms;
    while (Date.now() < until) {
      if (this.got.length > after) return this.got[after]!;
      await new Promise((wait) => setTimeout(wait, 100));
    }
    return null;
  }

  stop(): Promise<void> {
    return new Promise((done) => this.server.close(() => done()));
  }
}

/** What a browser holds of a subscription: its key pair and its secret. */
class Browserside {
  readonly ecdh = createECDH('prime256v1');
  readonly auth = randomBytes(16);

  constructor() {
    this.ecdh.generateKeys();
  }

  get p256dh(): string {
    return this.ecdh.getPublicKey().toString('base64url');
  }

  /** Opens a sealed notification as the browser would (RFC 8291). */
  open(body: Buffer): string {
    const salt = body.subarray(0, 16);
    expect(body.readUInt32BE(16)).toBe(4096);
    expect(body[20]).toBe(65);
    const sender = body.subarray(21, 86);
    const shared = this.ecdh.computeSecret(sender);
    const info = Buffer.concat([Buffer.from('WebPush: info\0'), this.ecdh.getPublicKey(), sender]);
    const ikm = Buffer.from(hkdfSync('sha256', shared, this.auth, info, 32));
    const key = Buffer.from(hkdfSync('sha256', ikm, salt, Buffer.from('Content-Encoding: aes128gcm\0'), 16));
    const nonce = Buffer.from(hkdfSync('sha256', ikm, salt, Buffer.from('Content-Encoding: nonce\0'), 12));
    const sealed = body.subarray(86);
    const cipher = createDecipheriv('aes-128-gcm', key, nonce);
    cipher.setAuthTag(sealed.subarray(sealed.length - 16));
    const record = Buffer.concat([cipher.update(sealed.subarray(0, sealed.length - 16)), cipher.final()]);
    expect(record[record.length - 1]).toBe(2);
    return record.subarray(0, record.length - 1).toString('utf8');
  }
}

/** Checks the sender's pass (VAPID) and gives what it claims. */
function pass(authorization: string | undefined): { aud: string; exp: number; sub: string; key: string } {
  const match = /^vapid t=([\w-]+)\.([\w-]+)\.([\w-]+), k=([\w-]+)$/.exec(authorization ?? '');
  expect(match, `authorization: ${authorization}`).not.toBeNull();
  const [, header, claims, signature, key] = match!;
  expect(JSON.parse(Buffer.from(header!, 'base64url').toString())).toEqual({ typ: 'JWT', alg: 'ES256' });
  const point = Buffer.from(key!, 'base64url');
  expect(point.length).toBe(65);
  const publicKey = createPublicKey({
    key: { kty: 'EC', crv: 'P-256', x: point.subarray(1, 33).toString('base64url'), y: point.subarray(33).toString('base64url') },
    format: 'jwk',
  });
  const good = verify(
    'sha256',
    Buffer.from(`${header}.${claims}`),
    { key: publicKey, dsaEncoding: 'ieee-p1363' },
    Buffer.from(signature!, 'base64url'),
  );
  expect(good, 'the pass is signed with the key it names').toBe(true);
  return { ...(JSON.parse(Buffer.from(claims!, 'base64url').toString()) as { aud: string; exp: number; sub: string }), key: key! };
}

function watch(page: Page): string[] {
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });
  return errors;
}

/**
 * A phone signed up as `name`. With `subscription`, its browser answers
 * the app's request to subscribe with that address and those keys: the
 * real thing would ask Google's push service, out of reach from a test.
 */
async function phone(
  browser: Browser,
  baseURL: string,
  name: string,
  subscription?: { endpoint: string; p256dh: string; auth: string },
): Promise<Page> {
  const context = await browser.newContext({ baseURL, permissions: subscription ? ['notifications'] : [] });
  if (subscription) await fakeSubscription(context, subscription);
  const page = await context.newPage();
  await page.goto('/');
  await page.getByRole('button', { name: 'Entra con il codice del team' }).click({ timeout: 60_000 });
  await page.getByLabel('Il tuo nome').fill(name);
  await page.getByLabel('Codice del team').fill(secret!);
  await page.getByRole('button', { name: 'Entra', exact: true }).click();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });
  return page;
}

/** Trillo goes off screen, or comes back, as when the person changes app. */
async function onScreen(page: Page, visible: boolean) {
  await page.evaluate((state) => {
    Object.defineProperty(document, 'visibilityState', { value: state, configurable: true });
    Object.defineProperty(document, 'hidden', { value: state === 'hidden', configurable: true });
    document.dispatchEvent(new Event('visibilitychange'));
  }, visible ? 'visible' : 'hidden');
}

test('a phone that is not looking is told with a notification that hides the text', async ({ browser, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  test.setTimeout(240_000);

  const service = await PushService.start();
  const browserside = new Browserside();
  const run = Date.now().toString(36);
  const annaName = `Anna ${run}`;
  const brunoName = `Bruno ${run}`;
  const endpoint = `${service.origin}/push/${run}`;
  try {
    const anna = await phone(browser, baseURL!, annaName);
    const bruno = await phone(browser, baseURL!, brunoName, {
      endpoint,
      p256dh: browserside.p256dh,
      auth: browserside.auth.toString('base64url'),
    });
    const errors = [anna, bruno].map(watch);

    // The home offers notifications first thing; Bruno says yes.
    await bruno.getByRole('button', { name: /Notifiche spente/ }).click();
    const sheet = bruno.getByRole('dialog', { name: 'Notifiche' });
    await expect(sheet).toContainText('dice chi ti scrive, non cosa');
    await sheet.getByRole('button', { name: 'Attiva le notifiche' }).click();
    await expect(sheet).toBeHidden({ timeout: 30_000 });
    await expect(bruno.getByRole('button', { name: /Notifiche spente/ })).toBeHidden();
    await bruno.getByRole('button', { name: /Apri profilo e impostazioni/ }).click();
    await bruno.getByRole('navigation', { name: 'Categorie' }).getByRole('button', { name: /^Notifiche/ }).click();
    await expect(bruno.getByRole('region', { name: 'Notifiche' })).toContainText('Notifiche attive');
    await bruno.getByRole('button', { name: 'Torna indietro' }).click();
    await bruno.getByRole('button', { name: 'Torna indietro' }).click();

    // Anna writes while Bruno has Trillo on screen: the message arrives
    // on his connection, and no notification leaves the server.
    await anna.getByRole('button', { name: 'Nuova chat o gruppo' }).click();
    await anna.locator('.person').filter({ hasText: brunoName }).click();
    const field = anna.getByLabel(`Messaggio per ${brunoName}`);
    await field.fill('ci sei?');
    await field.press('Enter');
    await expect(bruno.locator('.chat-row').filter({ hasText: annaName })).toContainText('ci sei?', { timeout: 30_000 });
    expect(await service.next(0, 1_500), 'no notification for who is looking').toBeNull();

    // Bruno puts the phone away; Anna writes again.
    await onScreen(bruno, false);
    await bruno.waitForTimeout(1_000);
    await field.fill('parola segreta 4711');
    await field.press('Enter');
    const first = await service.next(0);
    expect(first, 'a notification for who is not looking').not.toBeNull();
    expect(first!.path).toBe(`/push/${run}`);
    expect(first!.headers['content-encoding']).toBe('aes128gcm');
    expect(first!.headers.ttl).toBe('86400');
    expect(first!.headers.urgency).toBe('high');
    expect(first!.headers.topic).toMatch(/^[0-9a-f]{32}$/);
    const claims = pass(first!.headers.authorization);
    expect(claims.aud).toBe(service.origin);
    expect(claims.sub).toBe(new URL(baseURL!).origin);
    const now = Date.now() / 1000;
    expect(claims.exp).toBeGreaterThan(now + 3600);
    expect(claims.exp).toBeLessThan(now + 24 * 3600);
    // Signed with the very key the browser subscribed for.
    expect(claims.key).toBe(await bruno.evaluate(() => (window as unknown as { fakePush: { asked: string } }).fakePush.asked));

    const told = browserside.open(first!.body);
    const chat = (JSON.parse(told) as { notification: { data: { chat: string } } }).notification.data.chat;
    expect(JSON.parse(told)).toEqual({
      web_push: 8030,
      notification: {
        title: annaName,
        body: 'Nuovo messaggio',
        navigate: `${new URL(baseURL!).origin}/?chat=${chat}`,
        tag: `message:${chat}`,
        lang: 'it',
        renotify: true,
        requireInteraction: false,
        data: { chat, about: 'message' },
      },
    });
    // What was written is nowhere in what the push service got.
    expect(told).not.toContain('4711');
    expect(first!.body.toString('latin1')).not.toContain('4711');

    // Handed to Bruno's browser the way the push service would, the
    // app's service worker shows it (Chromium does not show this format
    // by itself).
    const devtools = await bruno.context().newCDPSession(bruno);
    const registered = new Promise<string>((found) => {
      devtools.on('ServiceWorker.workerRegistrationUpdated', (e) => {
        const mine = e.registrations.find((r) => r.scopeURL.startsWith(new URL(baseURL!).origin) && !r.isDeleted);
        if (mine) found(mine.registrationId);
      });
    });
    await devtools.send('ServiceWorker.enable');
    await devtools.send('ServiceWorker.deliverPushMessage', {
      origin: new URL(baseURL!).origin,
      registrationId: await registered,
      data: told,
    });
    await expect
      .poll(
        () =>
          bruno.evaluate(async () => {
            const registration = await navigator.serviceWorker.ready;
            return (await registration.getNotifications()).map((n) => ({
              title: n.title,
              body: n.body,
              tag: n.tag,
              data: n.data as unknown,
            }));
          }),
        { timeout: 15_000 },
      )
      .toEqual([
        {
          title: annaName,
          body: 'Nuovo messaggio',
          tag: `message:${chat}`,
          data: { navigate: `${new URL(baseURL!).origin}/?chat=${chat}`, chat },
        },
      ]);

    // A trillo says it is one, and is not kept for a phone that is off for hours.
    await anna.getByRole('button', { name: /^Trilli di oggi/ }).click();
    await anna.getByRole('dialog', { name: 'Trilli di oggi' }).getByRole('button', { name: /^Manda un trillo/ }).click();
    const second = await service.next(1);
    expect(second, 'a notification for the trillo').not.toBeNull();
    expect(second!.headers.ttl).toBe('3600');
    expect(second!.headers.authorization, 'the pass is kept, not made again').toBe(first!.headers.authorization);
    expect((JSON.parse(browserside.open(second!.body)) as { notification: { body: string } }).notification.body).toBe(
      'Ti ha mandato un trillo',
    );

    // The notification's address opens Trillo on that chat.
    await bruno.goto(`/?chat=${chat}`);
    await expect(bruno.getByLabel(`Messaggio per ${annaName}`)).toBeVisible({ timeout: 60_000 });
    await expect(bruno.locator('.turn:not(.mine) .bubble').filter({ hasText: 'parola segreta 4711' })).toBeVisible();
    expect(new URL(bruno.url()).search).toBe('');
    await expect(bruno.getByRole('region', { name: 'Notifiche' })).toHaveCount(0);

    // "Non disturbare" silences the phone: nothing leaves the server.
    await bruno.getByRole('button', { name: 'Torna alle chat' }).click();
    await bruno.getByRole('button', { name: /Apri profilo e impostazioni/ }).click();
    await bruno.getByRole('navigation', { name: 'Categorie' }).getByRole('button', { name: /^Notifiche/ }).click();
    await expect(bruno.getByRole('region', { name: 'Notifiche' })).toContainText('Notifiche attive', { timeout: 30_000 });
    await bruno.getByRole('button', { name: 'Torna indietro' }).click();
    await bruno.getByRole('region', { name: 'Il tuo profilo' }).getByRole('button').click();
    await bruno.getByRole('radio', { name: 'Non disturbare' }).click();
    await expect(bruno.getByRole('radio', { name: 'Non disturbare' })).toHaveAttribute('aria-checked', 'true');
    await onScreen(bruno, false);
    await bruno.waitForTimeout(1_000);
    await field.fill('disturbo?');
    await field.press('Enter');
    await expect(anna.locator('.turn.mine .bubble').filter({ hasText: 'disturbo?' })).toBeVisible();
    expect(await service.next(2, 2_000), 'no notification on "do not disturb"').toBeNull();

    // Available again, and a push service that says "this browser is
    // gone": the server forgets the subscription.
    await onScreen(bruno, true);
    await bruno.getByRole('radio', { name: 'Disponibile' }).click();
    await expect(bruno.getByRole('radio', { name: 'Disponibile' })).toHaveAttribute('aria-checked', 'true');
    await onScreen(bruno, false);
    await bruno.waitForTimeout(1_000);
    service.status = 410;
    await field.fill('uno');
    await field.press('Enter');
    expect(await service.next(2), 'told once more').not.toBeNull();
    await anna.waitForTimeout(1_000);
    service.status = 201;
    await field.fill('due');
    await field.press('Enter');
    await expect(anna.locator('.turn.mine .bubble').filter({ hasText: 'due' })).toBeVisible();
    expect(await service.next(3, 2_000), 'a subscription that is gone is not written to again').toBeNull();

    for (const seen of errors) expect(seen).toEqual([]);
  } finally {
    await service.stop();
  }
});

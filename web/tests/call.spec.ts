import { expect, test, type Browser, type Page } from '@playwright/test';

import { secret } from './computer';

// With TRILLO_TEST_LIVEKIT set, the server under test hands out tickets for
// a media server that is really there (LiveKit in development mode, at
// this address): two phones then call each other for real. Without it
// there is no media server, and the test checks what a phone does when it
// cannot reach one.
const mediaServer = process.env.TRILLO_TEST_LIVEKIT;

/** A phone of its own, with a camera and a microphone that ask nobody, signed up as `name`. */
async function phone(browser: Browser, baseURL: string, name: string): Promise<Page> {
  // Chromium asks the person before a page talks to another server on the
  // same machine or network, and a context given some permissions refuses
  // the rest: the media server of this test, on this machine, needs its own.
  const context = await browser.newContext({
    baseURL,
    permissions: ['microphone', 'camera', ...(mediaServer ? ['local-network-access'] : [])],
  });
  const page = await context.newPage();
  if (mediaServer) {
    // The page may talk to its own server and to secure media servers
    // only. The one of this test is plain, on this machine: it is added to
    // what the page's own policy allows, and the rest of the policy stays.
    const origin = new URL(mediaServer).origin;
    await page.route(
      (url) => url.pathname === '/',
      async (route) => {
        const response = await route.fetch();
        const policy = response.headers()['content-security-policy'] ?? '';
        expect(policy, 'la pagina arriva con la sua politica di sicurezza').toContain("connect-src 'self'");
        await route.fulfill({
          response,
          headers: {
            ...response.headers(),
            'content-security-policy': policy.replace(
              "connect-src 'self'",
              `connect-src 'self' ${origin.replace(/^http/, 'ws')} ${origin.replace(/^ws/, 'http')}`,
            ),
          },
        });
      },
    );
  }
  await page.goto('/');
  await page.getByRole('button', { name: 'Entra con il codice del team' }).click({ timeout: 60_000 });
  await page.getByLabel('Il tuo nome').fill(name);
  await page.getByLabel('Codice del team').fill(secret!);
  await page.getByRole('button', { name: 'Entra', exact: true }).click();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });
  return page;
}

/** Anna and Bruno, with a chat between them open on both phones. */
async function pair(browser: Browser, baseURL: string) {
  // Names of this run only: the test server keeps the people of earlier runs.
  const run = Date.now().toString(36);
  const annaName = `Anna ${run}`;
  const brunoName = `Bruno ${run}`;
  const anna = await phone(browser, baseURL, annaName);
  const bruno = await phone(browser, baseURL, brunoName);
  await anna.getByRole('button', { name: 'Nuova chat o gruppo' }).click();
  await anna.locator('.person').filter({ hasText: brunoName }).click();
  const field = anna.getByLabel(`Messaggio per ${brunoName}`);
  await field.fill('ti chiamo');
  await field.press('Enter');
  await bruno.locator('.chat-row').filter({ hasText: annaName }).click({ timeout: 30_000 });
  await expect(bruno.locator('.turn:not(.mine) .bubble')).toHaveText('ti chiamo', { timeout: 30_000 });
  return { anna, bruno, annaName, brunoName };
}

test('a call that cannot reach the media server says so and rings nobody', async ({ browser, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  test.skip(!!mediaServer, 'qui un server delle chiamate c\'è: vale la prova della chiamata vera');
  test.setTimeout(240_000);
  const { anna, bruno, brunoName } = await pair(browser, baseURL!);
  const broken: string[] = [];
  anna.on('pageerror', (e) => broken.push(String(e)));
  // What the page's security policy stops shows up in the console. The
  // worker that encrypts the frames and the calls library must pass; a
  // media server on this machine, without TLS, is rightly stopped.
  anna.on('console', (m) => {
    // (The calls library also asks that server, over plain HTTP, why it
    // could not connect: stopped the same way.)
    if (m.type() === 'error' && /Content Security Policy/i.test(m.text()) && !/(ws|http):\/\/127\.0\.0\.1[:/]/.test(m.text()))
      broken.push(m.text());
  });

  await anna.getByRole('button', { name: 'Chiama', exact: true }).click();
  await anna.getByRole('button', { name: 'Videochiamata', exact: true }).click();
  const call = anna.getByRole('region', { name: `Chiamata: ${brunoName}` });
  await expect(call).toBeVisible();
  await expect(call.getByRole('status')).toHaveText('Entro nella chiamata…');
  // The ticket came, the key was set, the worker that encrypts started:
  // only the media server is missing.
  await expect(call.getByRole('alert')).toContainText('Non riesco a raggiungere il server delle chiamate', {
    timeout: 120_000,
  });
  await expect(call.getByRole('button', { name: 'Riprova' })).toBeVisible();
  await call.getByRole('button', { name: 'Chiudi' }).click();
  await expect(call).toBeHidden();

  // Nobody was told of a call that never started.
  await anna.getByLabel(`Messaggio per ${brunoName}`).fill('niente, ti scrivo');
  await anna.getByLabel(`Messaggio per ${brunoName}`).press('Enter');
  await expect(bruno.locator('.turn:not(.mine) .bubble').last()).toHaveText('niente, ti scrivo', { timeout: 30_000 });
  await expect(bruno.locator('.bubble').filter({ hasText: 'avviata' })).toHaveCount(0);
  await expect(bruno.locator('.call-ring')).toHaveCount(0);

  // The list of calls opens, empty.
  await anna.getByRole('button', { name: 'Torna alle chat' }).click();
  await anna.getByRole('tab', { name: 'Chiamate' }).click();
  await expect(anna.getByText('Ancora nessuna chiamata')).toBeVisible();
  expect(broken).toEqual([]);
});

test('two phones call each other, encrypted, with video', async ({ browser, baseURL, request }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  test.skip(!mediaServer, 'TRILLO_TEST_LIVEKIT non impostato: nessun server delle chiamate');
  test.setTimeout(300_000);
  const { anna, bruno, annaName, brunoName } = await pair(browser, baseURL!);
  // The month's call traffic, as the daily check reads it.
  const usage = async () => {
    const res = await request.get('/api/v1/usage', { headers: { 'x-trillo-team-secret': secret! } });
    expect(res.ok()).toBe(true);
    return (await res.json()) as { call_bytes: number; call_seconds: number };
  };
  const before = await usage();
  const errors: string[] = [];
  for (const page of [anna, bruno]) {
    page.on('pageerror', (e) => errors.push(String(e)));
    page.on('console', (m) => {
      if (m.type() === 'error') errors.push(m.text());
    });
  }

  // Anna starts a video call: she is in, alone, and only then Bruno's phone rings.
  await anna.getByRole('button', { name: 'Chiama', exact: true }).click();
  await anna.getByRole('button', { name: 'Videochiamata', exact: true }).click();
  const annaCall = anna.getByRole('region', { name: `Chiamata: ${brunoName}` });
  // Either she is in, or her phone says why not: that, and what the
  // console held, is all a failed run leaves to read.
  const alone = annaCall.getByText('Per ora ci sei solo tu');
  await expect(alone.or(annaCall.getByRole('alert')).first()).toBeVisible({ timeout: 60_000 });
  if (!(await alone.isVisible())) {
    const said = (await annaCall.getByRole('alert').allInnerTexts()).join(' / ');
    // (An address of the media server carries the ticket: left out.)
    const seen = errors.map((line) => line.replace(/\?[^\s'"]*/g, '?…')).join('\n');
    throw new Error(`Anna non entra nella chiamata. Sullo schermo: «${said}». Nella console:\n${seen}`);
  }
  await expect(annaCall.getByText('cifrata end-to-end')).toBeVisible();
  await expect(annaCall.getByRole('button', { name: 'Chiudi il microfono' })).toBeVisible({ timeout: 30_000 });
  await expect(annaCall.getByRole('button', { name: 'Spegni la fotocamera' })).toBeVisible({ timeout: 30_000 });

  const ring = bruno.getByRole('alertdialog');
  await expect(ring).toContainText('Ti sta videochiamando', { timeout: 30_000 });
  await ring.getByRole('button', { name: 'Rispondi con il video' }).click();
  const brunoCall = bruno.getByRole('region', { name: `Chiamata: ${annaName}` });
  await expect(brunoCall.getByLabel('Con te: 1')).toBeVisible({ timeout: 60_000 });
  await expect(annaCall.getByLabel('Con te: 1')).toBeVisible({ timeout: 30_000 });

  // Each sees the other's camera, decrypted: a picture with a size, that moves on.
  for (const call of [annaCall, brunoCall]) {
    const video = call.locator('.call-tile.main video');
    await expect(video).toBeVisible({ timeout: 30_000 });
    await expect
      .poll(() => video.evaluate((v: HTMLVideoElement) => v.videoWidth > 0 && v.currentTime > 0), { timeout: 30_000 })
      .toBe(true);
    await expect(call.getByText('cifrata end-to-end')).toBeVisible();
    await expect(call.getByText('Non riesco a decifrare')).toHaveCount(0);
  }

  // Bruno closes his microphone: Anna sees it.
  await brunoCall.getByRole('button', { name: 'Chiudi il microfono' }).click();
  await expect(annaCall.locator('.call-tile.main')).toHaveAccessibleName(/microfono chiuso/, { timeout: 30_000 });
  await brunoCall.getByRole('button', { name: 'Apri il microfono' }).click();
  await expect(annaCall.locator('.call-tile.main')).not.toHaveAccessibleName(/microfono chiuso/, { timeout: 30_000 });

  // Anna puts the call away with the phone's "back": it goes on, and comes back.
  await anna.goBack();
  await expect(annaCall).toBeHidden();
  const strip = anna.getByRole('button', { name: /Chiamata in corso/ });
  await expect(strip).toBeVisible();
  await expect(anna.locator('.bubble').filter({ hasText: 'Videochiamata avviata' })).toBeVisible({ timeout: 30_000 });
  await expect(brunoCall.getByLabel('Con te: 1')).toBeVisible();
  await strip.click();
  await expect(annaCall.getByLabel('Con te: 1')).toBeVisible();

  // Anna leaves: Bruno stays alone, then leaves too.
  await annaCall.getByRole('button', { name: 'Esci dalla chiamata' }).click();
  await expect(annaCall).toBeHidden();
  await expect(brunoCall.getByText('Per ora ci sei solo tu')).toBeVisible({ timeout: 30_000 });
  await brunoCall.getByRole('button', { name: 'Esci dalla chiamata' }).click();
  await expect(brunoCall).toBeHidden();

  // Both phones told the server what they received. The test camera and
  // microphone send little in a short call (tens of kB): the check is that
  // the count grows, not how much.
  await expect
    .poll(async () => (await usage()).call_bytes - before.call_bytes, { timeout: 30_000 })
    .toBeGreaterThan(10_000);
  expect((await usage()).call_seconds - before.call_seconds).toBeGreaterThan(0);

  // Nobody is in it any more: the chat says how long it went, with nothing to join.
  const over = bruno.locator('.bubble[data-kind="call"]').last();
  await expect(over.locator('.call-over')).toContainText(/Videochiamata\s*\d+ (s|min)/u, { timeout: 30_000 });
  await expect(over.getByRole('button', { name: 'Entra nella videochiamata' })).toHaveCount(0);
  await bruno.getByRole('button', { name: 'Torna alle chat' }).click();
  await bruno.getByRole('tab', { name: 'Chiamate' }).click();
  // Both told their devices when they left: the history knows how long it went.
  const row = bruno.locator('.call-row').first();
  await expect(row).toContainText(annaName.split(' ')[0]!);
  await expect(row).toContainText(/\d+ (s|min)/u, { timeout: 30_000 });
  await row.click();
  const sheet = bruno.getByRole('dialog');
  await expect(sheet.getByText(`Tutte le chiamate con ${annaName.split(' ')[0]}`)).toBeVisible();
  await expect(sheet.locator('.call-past-row').first()).toContainText('In arrivo · Video');
  expect(errors).toEqual([]);
});

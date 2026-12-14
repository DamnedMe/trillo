import { devices, expect, test, type Browser, type Page } from '@playwright/test';

import { secret, startComputer } from './computer';
import { fakeSubscription, SOME_SUBSCRIPTION } from './fakes';

// Trillo on an iPhone: first on the Home Screen, then linked from its
// icon (see src/home.ts). The browser here is Chromium saying it is an
// iPhone: what the page does is tested, what an iPhone does with it
// (keeping the icon's address, the icon's separate storage) is not.

const IPHONE = devices['iPhone 14'].userAgent;

function watch(page: Page): string[] {
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });
  return errors;
}

/** An iPhone's Safari tab, or (with `icon`) Trillo opened from its icon on the Home Screen. */
async function iphone(browser: Browser, baseURL: string, icon: boolean): Promise<Page> {
  const context = await browser.newContext({
    baseURL,
    userAgent: IPHONE,
    // An icon may ask about notifications (the test browser would refuse
    // them outright otherwise), and gets a subscription of the test's own.
    permissions: ['clipboard-read', 'clipboard-write', ...(icon ? ['notifications'] : [])],
  });
  if (icon) {
    await context.addInitScript(() => Object.defineProperty(navigator, 'standalone', { value: true }));
    await fakeSubscription(context, SOME_SUBSCRIPTION);
  }
  return context.newPage();
}

test('in Safari an iPhone is sent to the Home Screen first, with the code for the icon', async ({ browser, baseURL }) => {
  const page = await iphone(browser, baseURL!, false);
  const errors = watch(page);
  const code = 'codice-di-prova-1234567890abcdefghij';

  await page.goto(`/#collega=${code}`);
  await expect(page.getByRole('heading', { name: 'Trillo sul tuo iPhone' })).toBeVisible({ timeout: 60_000 });
  await expect(page.locator('.steps > li')).toHaveCount(3);
  await expect(page.locator('.steps')).toContainText('Il collegamento riparte da lì');
  // Nothing is linked here: the code waits, on the address the icon will start from.
  expect(new URL(page.url()).hash).toBe(`#collega=${code}`);
  const manifest = await page.evaluate(() => {
    const href = document.querySelector<HTMLLinkElement>('link[rel="manifest"]')!.href;
    return JSON.parse(decodeURIComponent(href.slice(href.indexOf(',') + 1))) as Record<string, unknown>;
  });
  const origin = new URL(baseURL!).origin;
  expect(manifest).toMatchObject({
    name: 'Trillo',
    display: 'standalone',
    start_url: `${origin}/#collega=${code}`,
    scope: `${origin}/`,
  });

  // Added: the page says where to go on, and copies the code by itself
  // for the case the icon did not bring it along.
  await page.getByRole('button', { name: 'Fatto, l\'ho aggiunta' }).click();
  await expect(page.getByRole('heading', { name: 'Ora apri Trillo dalla nuova icona' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Codice copiato' })).toBeVisible();
  await expect(page.locator('.first')).toContainText('basta toccare «Incolla e collega»');
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(`${origin}/#collega=${code}`);

  // Who would rather stay in Safari can: the link starts here (and this
  // made-up code is refused), and the code leaves the address.
  await page.getByRole('button', { name: 'Rivedi i passi' }).click();
  await page.getByRole('button', { name: 'Continua in Safari, senza notifiche' }).click();
  await expect(page.getByRole('heading', { name: 'Trillo sul telefono' })).toBeVisible({ timeout: 60_000 });
  await expect(page.getByRole('alert')).toContainText('Il codice non vale più');
  expect(new URL(page.url()).hash).toBe('');

  expect(errors.filter((e) => !e.includes('Failed to load resource'))).toEqual([]);
});

test('an icon keeps starting from its code, which is tried only once', async ({ browser, baseURL }) => {
  const page = await iphone(browser, baseURL!, true);
  const code = 'codice-di-prova-abcdefghij1234567890';

  // The first launch tries the code (made up: refused), and takes it off the address.
  await page.goto(`/#collega=${code}`);
  await expect(page.getByRole('alert')).toContainText('Il codice non vale più', { timeout: 60_000 });
  await expect(page.getByRole('alert')).toContainText('copialo e incollalo qui');
  expect(new URL(page.url()).hash).toBe('');

  // The next launches start from the same address and do not try it again.
  await page.goto('about:blank');
  await page.goto(`/#collega=${code}`);
  await expect(page.getByRole('button', { name: 'Incolla e collega' })).toBeVisible({ timeout: 60_000 });
  await expect(page.getByRole('alert')).toHaveCount(0);
  await expect(page.locator('.first')).toContainText('Si apre Safari: lì tocca «Fatto, l\'ho aggiunta»');

  // Something else in the clipboard: the one tap opens the field and says so, nothing is tried.
  await page.evaluate(() => navigator.clipboard.writeText('ciao, ci vediamo alle 5'));
  await page.getByRole('button', { name: 'Incolla e collega' }).click();
  await expect(page.getByLabel('Codice di collegamento')).toHaveValue('ciao, ci vediamo alle 5');
  await expect(page.getByRole('alert')).toContainText('non è un codice di collegamento');
  await expect(page.getByRole('button', { name: 'Collega questo telefono' })).toHaveCount(0);
});

test('the icon on the Home Screen is linked by pasting the code copied in Safari', async ({ browser, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  test.setTimeout(600_000);

  const computer = startComputer(baseURL!, true);
  await computer.said('pronto');
  const code = await computer.said('collega');
  const address = `${new URL(baseURL!).origin}/#collega=${code}`;

  const page = await iphone(browser, baseURL!, true);
  const errors = watch(page);
  await page.goto('/');
  await expect(page.getByRole('button', { name: 'Incolla e collega' })).toBeVisible({ timeout: 60_000 });

  // One tap reads what Safari copied (the whole address of the QR code) and links.
  await page.evaluate((text) => navigator.clipboard.writeText(text), address);
  await page.getByRole('button', { name: 'Incolla e collega' }).click();

  // From here on it is the link as anywhere else.
  const digits = page.locator('.digits');
  await expect(digits).toBeVisible({ timeout: 60_000 });
  expect(await digits.innerText()).toBe(await computer.said('codice'));
  await expect(page.getByRole('heading', { name: 'Tutto pronto' })).toBeVisible({ timeout: 60_000 });

  // The link ends by asking about notifications. The yes opens the app
  // with them on, and the home has nothing left to ask.
  await expect(page.locator('.first')).toContainText('Attiva le notifiche per ricevere messaggi');
  await expect(page.getByRole('button', { name: 'Più tardi' })).toBeVisible();
  await page.getByRole('button', { name: 'Attiva le notifiche' }).click();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });
  await expect(page.locator('.chat-row').filter({ hasText: 'Appunti' })).toBeVisible();
  await expect(page.getByRole('button', { name: /Notifiche spente/ })).toHaveCount(0);
  await page.getByRole('button', { name: /Apri profilo e impostazioni/ }).click();
  await page.getByRole('navigation', { name: 'Categorie' }).getByRole('button', { name: /^Notifiche/ }).click();
  await expect(page.getByRole('region', { name: 'Notifiche' })).toContainText('Notifiche attive');

  expect(errors).toEqual([]);
});

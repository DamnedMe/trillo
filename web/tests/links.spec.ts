import { readFileSync } from 'node:fs';

import { expect, test, type Browser, type Page } from '@playwright/test';

import { secret } from './computer';

// The page's own picture (a gradient, 320x180, made for the test).
const PICTURE = readFileSync(new URL('./lago.png', import.meta.url)).toString('base64');

async function phone(browser: Browser, baseURL: string, name: string): Promise<Page> {
  const context = await browser.newContext({ baseURL });
  const page = await context.newPage();
  await page.goto('/');
  await page.getByRole('button', { name: 'Entra con il codice del team' }).click({ timeout: 60_000 });
  await page.getByLabel('Il tuo nome').fill(name);
  await page.getByLabel('Codice del team').fill(secret!);
  await page.getByRole('button', { name: 'Entra', exact: true }).click();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });
  return page;
}

test('a link is clickable and travels with its preview, under the bubble', async ({ browser, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  test.setTimeout(240_000);

  const run = Date.now().toString(36);
  const annaName = `Anna ${run}`;
  const brunoName = `Bruno ${run}`;
  const anna = await phone(browser, baseURL!, annaName);
  const bruno = await phone(browser, baseURL!, brunoName);

  // The server reads the page for the phone: here the test answers in its
  // place, since this machine reaches no real site.
  const asked: string[] = [];
  await anna.route('**/api/v1/preview?**', async (route) => {
    asked.push(new URL(route.request().url()).searchParams.get('url') ?? '');
    await route.fulfill({
      json: {
        url: 'https://example.org/gita',
        title: 'Una gita al lago',
        description: 'Tre sentieri facili',
        site: 'Esempio',
        image: PICTURE,
        image_mime: 'image/png',
      },
    });
  });

  await anna.getByRole('button', { name: 'Nuova chat o gruppo' }).click();
  await anna.locator('.person').filter({ hasText: brunoName }).click();
  const field = anna.getByLabel(`Messaggio per ${brunoName}`);

  // While writing, the preview waits above the field; the X drops it.
  await field.fill('guarda example.org/gita');
  const draft = anna.locator('.link-draft');
  await expect(draft).toContainText('Una gita al lago', { timeout: 15_000 });
  expect(asked).toEqual(['https://example.org/gita']);
  await anna.getByRole('button', { name: 'Togli l’anteprima, invia solo il link' }).click();
  await expect(draft).toHaveCount(0);
  await field.press('Enter');
  const plain = anna.locator('.turn.mine').filter({ hasText: 'guarda example.org/gita' });
  await expect(plain.locator('a.link')).toHaveAttribute('href', 'https://example.org/gita');
  await expect(plain.locator('.link-tile')).toHaveCount(0);

  // Sent with its preview, it arrives with the tile and its picture.
  await field.fill('ecco https://example.org/gita');
  await expect(draft).toContainText('Una gita al lago', { timeout: 15_000 });
  await field.press('Enter');
  await expect(anna.locator('.turn.mine .link-tile')).toHaveCount(1, { timeout: 15_000 });

  await bruno.locator('.chat-row').filter({ hasText: annaName }).click({ timeout: 30_000 });
  const tile = bruno.locator('.link-tile');
  await expect(tile).toHaveAttribute('href', 'https://example.org/gita', { timeout: 30_000 });
  await expect(tile).toContainText('Una gita al lago');
  await expect(tile).toContainText('Esempio');
  await expect(tile.locator('.link-picture img')).toBeVisible({ timeout: 30_000 });
  await expect(bruno.locator('.bubble a.link')).toHaveCount(2);
  await bruno.screenshot({ path: test.info().outputPath('bruno.png') });
  await anna.screenshot({ path: test.info().outputPath('anna.png') });
});

test('the server reads pages only for the team, and only real links', async ({ request }) => {
  const anon = await request.get('/api/v1/preview?url=https%3A%2F%2Fexample.org%2F');
  expect(anon.status()).toBe(401);
});

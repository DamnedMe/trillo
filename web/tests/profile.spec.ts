import { readFileSync } from 'node:fs';

import { expect, test, type Browser, type Page } from '@playwright/test';

import { secret } from './computer';

// A wide picture: the app must cut its middle square.
const PHOTO = readFileSync(new URL('./foto-prova.png', import.meta.url));

/** A phone of its own, signed up as `name`. */
async function phone(browser: Browser, baseURL: string, name: string): Promise<Page> {
  const context = await browser.newContext({ baseURL, viewport: { width: 390, height: 844 } });
  const page = await context.newPage();
  await page.goto('/');
  await page.getByRole('button', { name: 'Entra con il codice del team' }).click({ timeout: 60_000 });
  await page.getByLabel('Il tuo nome').fill(name);
  await page.getByLabel('Codice del team').fill(secret!);
  await page.getByRole('button', { name: 'Entra', exact: true }).click();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });
  return page;
}

test('a photo set on one phone shows in the profile opened from the chat', async ({ browser, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  test.setTimeout(180_000);

  const run = Date.now().toString(36);
  const annaName = `Anna ${run}`;
  const brunoName = `Bruno ${run}`;
  const anna = await phone(browser, baseURL!, annaName);
  const bruno = await phone(browser, baseURL!, brunoName);
  const errors: string[] = [];
  for (const page of [anna, bruno]) page.on('pageerror', (e) => errors.push(String(e)));

  // Bruno picks a photo and writes a status line.
  await bruno.getByRole('button', { name: /Apri profilo e impostazioni/ }).click();
  await bruno.getByRole('region', { name: 'Il tuo profilo' }).getByRole('button').click();
  await bruno.locator('.photo-pick input[type=file]').setInputFiles({
    name: 'foto.png',
    mimeType: 'image/png',
    buffer: PHOTO,
  });
  const mine = bruno.locator('.photo-pick img.avatar-photo');
  await expect(mine).toBeVisible({ timeout: 30_000 });
  // Cut square and small: what travels is at most 256 by 256.
  expect(await mine.evaluate((img: HTMLImageElement) => [img.naturalWidth, img.naturalHeight])).toEqual([256, 256]);
  await bruno.getByLabel('Messaggio di stato').fill('In riunione fino alle 15');
  await bruno.getByLabel('Messaggio di stato').press('Enter');

  // Anna writes to Bruno, then taps his name in the chat's bar.
  await anna.getByRole('button', { name: 'Nuova chat o gruppo' }).click();
  await anna.locator('.person').filter({ hasText: brunoName }).click();
  const field = anna.getByLabel(`Messaggio per ${brunoName}`);
  await field.fill('ciao');
  await field.press('Enter');
  // His photo arrives by itself, through the live connection.
  await expect(anna.locator('.bar-who img.avatar-photo')).toBeVisible({ timeout: 30_000 });
  await anna.getByRole('button', { name: `Profilo di ${brunoName}` }).click();
  const card = anna.getByRole('dialog', { name: 'Profilo' });
  await expect(card.locator('h2')).toHaveText(brunoName);
  await expect(card.locator('.person-status')).toHaveText('In riunione fino alle 15', { timeout: 30_000 });
  await expect(card.locator('img.avatar-photo')).toBeVisible();
  await expect(card.getByRole('button', { name: 'Trillo' })).toBeVisible();
  await anna.waitForTimeout(400);
  await anna.screenshot({ path: test.info().outputPath('profilo-telefono.png') });

  // Bruno takes the photo away: his initials come back.
  await bruno.getByRole('button', { name: 'Togli la foto' }).click();
  await expect(mine).toHaveCount(0, { timeout: 30_000 });
  await expect(bruno.locator('.photo-pick .avatar')).toContainText('B');

  expect(errors).toEqual([]);
});

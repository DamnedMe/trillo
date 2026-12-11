import { expect, test, type Browser, type Page } from '@playwright/test';

import { secret } from './computer';

/** A phone of its own (nothing shared with the others), signed up as `name`. */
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

test('one trillo a minute: the bell recharges in a ring', async ({ browser, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  test.setTimeout(180_000);

  const run = Date.now().toString(36);
  const annaName = `Anna ${run}`;
  const brunoName = `Bruno ${run}`;
  const anna = await phone(browser, baseURL!, annaName);
  const bruno = await phone(browser, baseURL!, brunoName);

  await anna.getByRole('button', { name: 'Nuova chat o gruppo' }).click();
  await anna.locator('.person').filter({ hasText: brunoName }).click();
  const field = anna.getByLabel(`Messaggio per ${brunoName}`);
  await field.fill('ciao');
  await field.press('Enter');

  // The first trillo goes, and the bell starts recharging.
  await anna.getByRole('button', { name: 'Manda un trillo' }).click();
  const resting = anna.getByRole('button', { name: /^Trillo in ricarica, pronto tra \d+ secondi$/ });
  await expect(resting).toBeVisible();
  await expect(anna.locator('.nudge-ring .charge')).toBeVisible();
  await expect(bruno.locator('.chat-row.trillo')).toBeVisible({ timeout: 30_000 });

  // A second tap inside the minute says how long is left and sends nothing.
  await resting.click();
  await expect(anna.getByRole('alert')).toHaveText(/^Un trillo al minuto: il prossimo tra \d+ secondi\.$/);
  await expect(anna.locator('.bubble').filter({ hasText: /trillo/i })).toHaveCount(1);

  // Back and in again: the ring is still there, it lives in the chat, not on the screen.
  await anna.getByRole('button', { name: 'Torna alle chat' }).click();
  await anna.locator('.chat-row').filter({ hasText: brunoName }).click();
  await expect(anna.getByRole('button', { name: /^Trillo in ricarica/ })).toBeVisible();
});

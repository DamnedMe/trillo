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

test('trilli are counted on the bell, one a minute, and do not fill the chat', async ({ browser, baseURL }) => {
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

  // The bell opens the trilli of today; from there the first trillo goes,
  // and the bell starts recharging with a magenta 1 on its corner.
  const bell = anna.getByRole('button', { name: /^Trilli di oggi/ });
  await expect(bell).toHaveAccessibleName('Trilli di oggi: nessuno');
  await bell.click();
  const sheet = anna.getByRole('dialog', { name: 'Trilli di oggi' });
  await expect(sheet.getByText('Nessun trillo oggi.')).toBeVisible();
  await sheet.getByRole('button', { name: 'Manda un trillo a Bruno' }).click();
  await expect(sheet).toBeHidden();
  await expect(bell).toHaveAccessibleName(/^Trilli di oggi: 1\. Il prossimo tra \d+ secondi$/);
  await expect(anna.locator('.nudge-count')).toHaveText('1');
  await expect(anna.locator('.nudge-ring .charge')).toBeVisible();
  await expect(bruno.locator('.chat-row.trillo')).toBeVisible({ timeout: 30_000 });

  // The chat has no line for it: it is in the sheet, with the button
  // waiting for the minute to pass.
  await expect(anna.getByText(/^Hai mandato un trillo/)).toHaveCount(0);
  await bell.click();
  await expect(sheet.locator('.trilli-list li')).toHaveCount(1);
  await expect(sheet.getByText('Hai mandato un trillo')).toBeVisible();
  await expect(sheet.getByRole('button', { name: /^Il prossimo tra \d+ secondi$/ })).toBeDisabled();
  await anna.getByRole('button', { name: 'Chiudi', exact: true }).last().click({ position: { x: 20, y: 20 } });
  await expect(sheet).toBeHidden();

  // Bruno sees the same count on his bell, and no line in the chat.
  await bruno.locator('.chat-row').filter({ hasText: annaName }).click();
  await expect(bruno.locator('.nudge-count')).toHaveText('1');
  await expect(bruno.getByText(/mandato un trillo/)).toHaveCount(0);
  await bruno.getByRole('button', { name: /^Trilli di oggi/ }).click();
  await expect(bruno.getByRole('dialog', { name: 'Trilli di oggi' }).getByText('Anna ti ha mandato un trillo')).toBeVisible();

  // Back and in again: the ring is still there, it lives in the chat, not on the screen.
  await anna.getByRole('button', { name: 'Torna alle chat' }).click();
  await anna.locator('.chat-row').filter({ hasText: brunoName }).click();
  await expect(anna.getByRole('button', { name: /^Trilli di oggi: 1\. Il prossimo tra/ })).toBeVisible();
});

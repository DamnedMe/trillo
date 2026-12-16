import { expect, test } from '@playwright/test';

import { secret } from './computer';

test('the widgets of the home are chosen from their last card, and stay chosen', async ({ page }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');

  await page.goto('/');
  await page.getByRole('button', { name: 'Entra con il codice del team' }).click({ timeout: 60_000 });
  await page.getByLabel('Il tuo nome').fill(`Wanda ${Date.now().toString(36)}`);
  await page.getByLabel('Codice del team').fill(secret!);
  await page.getByRole('button', { name: 'Entra', exact: true }).click();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });

  const strip = page.getByRole('group', { name: 'Widget, scorri di lato' });
  const titles = () => strip.locator('.widget .two-lines > span:first-child').allInnerTexts();
  await expect(strip.getByText('Il team adesso')).toBeAttached();
  await expect(strip.getByText('Widget della home')).toBeAttached();

  // The last card opens the sheet.
  await strip.getByRole('button', { name: 'Scegli', exact: true }).click();
  const sheet = page.getByRole('dialog', { name: 'Widget della home' });
  await expect(sheet).toBeVisible();

  // Off goes the team; back on, it comes after the meeting, and moves up.
  await sheet.getByRole('switch', { name: /Il team adesso/ }).click();
  await expect(strip.getByText('Il team adesso')).toHaveCount(0);
  await sheet.getByRole('switch', { name: /Il team adesso/ }).click();
  await expect(strip.getByText('Il team adesso')).toBeAttached();
  await sheet.getByRole('button', { name: 'Sposta in su Il team adesso' }).click();
  // (A new person has no meetings: the calendar widget says "Calendario".)
  const order = await titles();
  expect(order.indexOf('Il team adesso')).toBeLessThan(order.indexOf('Calendario'));

  // The choice stays after a reload.
  await page.locator('.scrim').click();
  await page.reload();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });
  await expect.poll(titles).toEqual(order);

  // A long press on a widget opens the same sheet.
  const team = strip.locator('.widget').filter({ hasText: 'Il team adesso' });
  await team.scrollIntoViewIfNeeded();
  await team.dispatchEvent('contextmenu');
  await expect(page.getByRole('dialog', { name: 'Widget della home' })).toBeVisible();
});

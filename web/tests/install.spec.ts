import { expect, test } from '@playwright/test';

import { secret } from './computer';

// An Android phone: the browser says the page can be installed, and the
// home offers it once notifications are settled. The test plays the
// browser's part (headless Chromium never makes the offer itself).
test('a phone that can install Trillo is offered it once, and again from the settings', async ({ browser, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  // Granting one permission refuses the others: notifications are "blocked"
  // here, so the home has nothing else to ask.
  const context = await browser.newContext({ baseURL, permissions: ['clipboard-read'] });
  const page = await context.newPage();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(String(e)));

  await page.goto('/');
  await page.getByRole('button', { name: 'Entra con il codice del team' }).click();
  await page.getByLabel('Il tuo nome').fill('Telefono da installare');
  await page.getByLabel('Codice del team').fill(secret!);
  await page.getByRole('button', { name: 'Entra', exact: true }).click();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });
  const widget = page.getByRole('button', { name: /Trillo come app/ });
  await expect(widget).toHaveCount(0);

  // The browser's offer: `prompt` shows its question, `userChoice` the answer.
  const offer = (answer: 'accepted' | 'dismissed') =>
    page.evaluate((outcome) => {
      const event = new Event('beforeinstallprompt', { cancelable: true }) as Event & Record<string, unknown>;
      const state = window as unknown as { asked: number };
      state.asked = 0;
      event.prompt = () => {
        state.asked += 1;
        return Promise.resolve();
      };
      event.userChoice = Promise.resolve({ outcome });
      window.dispatchEvent(event);
      return event.defaultPrevented;
    }, answer);
  const asked = () => page.evaluate(() => (window as unknown as { asked: number }).asked);

  // The page keeps the browser's own bar away and shows its widget, first.
  expect(await offer('dismissed')).toBe(true);
  await expect(widget).toBeVisible();
  await expect(page.locator('.widgets > *').first()).toContainText('Installalo su questo telefono');
  // A no is remembered: the widget goes, and a later offer does not bring it back.
  await widget.click();
  await expect(widget).toHaveCount(0);
  expect(await asked()).toBe(1);
  await offer('accepted');
  await expect(widget).toHaveCount(0);

  // The settings still have the way.
  await page.getByRole('button', { name: /Apri profilo e impostazioni/ }).click();
  const button = page.getByRole('button', { name: 'Installa Trillo su questo telefono' });
  await button.click();
  expect(await asked()).toBe(1);
  // An offer is good for one question: the button goes with it.
  await expect(button).toHaveCount(0);

  expect(errors).toEqual([]);
  await context.close();
});

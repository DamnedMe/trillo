import { expect, test } from '@playwright/test';

const NEEDED = ['engine', 'storage', 'archive', 'mls', 'files', 'server'];

test('the phone check passes and the archive survives a reload', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });

  await page.goto('/');
  await expect(page.locator('.verdict')).toHaveAttribute('data-done', 'yes', { timeout: 60_000 });
  for (const id of NEEDED) {
    await expect(page.locator(`.row[data-id="${id}"]`), id).toHaveAttribute('data-state', 'ok');
  }
  await expect(page.locator('.verdict h2')).toHaveText('Questo telefono può far girare Trillo');

  // The counter turns green once the archive is found again.
  await page.reload();
  await expect(page.locator('.verdict')).toHaveAttribute('data-done', 'yes', { timeout: 60_000 });
  await expect(page.locator('.row[data-id="counter"]')).toHaveAttribute('data-state', 'ok');

  // Nothing the security policy had to block, no script error.
  expect(errors).toEqual([]);
});

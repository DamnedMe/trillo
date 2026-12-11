import { expect, type Page } from '@playwright/test';

const NEEDED = ['engine', 'storage', 'archive', 'mls', 'files', 'server'];

/** Runs "Verifica del telefono" in `page`: every needed row green, and the archive found again after a reload. */
export async function phoneCheck(page: Page): Promise<void> {
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });

  await page.goto('/?verifica');
  await expect(page.locator('.verdict')).toHaveAttribute('data-done', 'yes', { timeout: 60_000 });
  // Each row with what it says, so that a failure tells why.
  const rows = await page
    .locator('.row')
    .evaluateAll((all) =>
      all.map((row) => ({
        id: (row as HTMLElement).dataset.id!,
        state: (row as HTMLElement).dataset.state!,
        says: (row as HTMLElement).innerText.replace(/\s+/g, ' '),
      })),
    );
  const failed = rows.filter((row) => NEEDED.includes(row.id) && row.state !== 'ok');
  expect(failed, 'le righe che servono sono tutte verdi').toEqual([]);
  await expect(page.locator('.verdict h2')).toHaveText('Questo telefono può far girare Trillo');

  // The counter turns green once the archive is found again.
  await page.reload();
  await expect(page.locator('.verdict')).toHaveAttribute('data-done', 'yes', { timeout: 60_000 });
  await expect(page.locator('.row[data-id="counter"]')).toHaveAttribute('data-state', 'ok');

  // Nothing the security policy had to block, no script error.
  expect(errors).toEqual([]);
}

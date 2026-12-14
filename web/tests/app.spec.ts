import { expect, test, type Page } from '@playwright/test';

import { secret, startComputer } from './computer';

/** Collects what must stay empty: script errors, and what the security policy blocks. */
function watch(page: Page): string[] {
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });
  return errors;
}

test('a new person signs up on the phone and chats from its screens', async ({ page, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  // The first build of the computer can take minutes.
  test.setTimeout(600_000);
  const errors = watch(page);

  const computer = startComputer(baseURL!);
  const computerId = await computer.said('pronto');

  // First run: no account, so the phone says how to get one.
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Trillo sul telefono' })).toBeVisible({ timeout: 60_000 });
  await page.getByRole('button', { name: 'Entra con il codice del team' }).click();
  await page.getByLabel('Il tuo nome').fill('Telefono di prova');
  await page.getByLabel('Codice del team').fill(secret!);
  await page.getByRole('button', { name: 'Entra', exact: true }).click();

  // The home. (The team's chat shows up once a colleague's Trillo lets the
  // newcomer in, so it is not waited for here.)
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });

  // A chat with the computer, started from the pencil.
  await page.getByRole('button', { name: 'Nuova chat o gruppo' }).click();
  await page.locator(`.person[data-user="${computerId}"]`).click();
  await expect(page.getByRole('heading', { name: 'Computer di prova' })).toBeVisible();
  const field = page.getByLabel('Messaggio per Computer di prova');
  await field.fill('ciao dal telefono');
  await page.getByRole('button', { name: 'Invia' }).click();
  await expect(field).toHaveValue('');
  await expect(page.locator('.turn.mine .bubble')).toHaveText('ciao dal telefono');
  // The answer arrives by itself, pushed by the live connection.
  await expect(page.locator('.turn:not(.mine) .bubble')).toHaveText('ciao dal computer', { timeout: 30_000 });
  expect(await computer.done).toBe(0);

  // Back in the list the chat shows its last message, already read.
  await page.getByRole('button', { name: 'Torna alle chat' }).click();
  const row = page.locator('.chat-row').filter({ hasText: 'Computer di prova' });
  await expect(row.locator('.preview')).toHaveText('ciao dal computer');
  await expect(row.locator('.pill')).toHaveCount(0);

  // The theme is the person's choice and stays after a reload, like the chats.
  await page.getByRole('button', { name: /Apri profilo e impostazioni/ }).click();
  await page.getByRole('navigation', { name: 'Categorie' }).getByRole('button', { name: /^Dispositivi/ }).click();
  await expect(page.locator('.device').filter({ hasText: 'Questo telefono' })).toBeVisible();
  await page.getByRole('button', { name: 'Torna indietro' }).click();
  await page.getByRole('navigation', { name: 'Categorie' }).getByRole('button', { name: /^Aspetto/ }).click();
  await page.getByRole('radio', { name: 'Scuro' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-tema', 'scuro');
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('data-tema', 'scuro');
  await expect(page.locator('.chat-row').filter({ hasText: 'Computer di prova' })).toBeVisible({ timeout: 60_000 });

  expect(errors).toEqual([]);
});

test('the address of a QR code links the phone, which can then sign itself out', async ({ page, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  test.setTimeout(600_000);
  const errors = watch(page);

  const computer = startComputer(baseURL!, true);
  await computer.said('pronto');
  const code = await computer.said('collega');

  // What the computer's QR code says. The phone shows the six digits, the
  // computer the same ones, and its yes opens the app.
  await page.goto(`/#collega=${code}`);
  const digits = page.locator('.digits');
  await expect(digits).toBeVisible({ timeout: 60_000 });
  expect(await digits.innerText()).toBe(await computer.said('codice'));
  // The code is gone from the address: it must not stay in the history.
  expect(new URL(page.url()).hash).toBe('');
  // The chats so far come over from the computer before the app opens.
  await expect(page.getByRole('heading', { name: 'Tutto pronto' })).toBeVisible({ timeout: 60_000 });
  await expect(page.locator('.first')).toContainText(/con \d+ messaggi/);
  // The link ends by offering notifications, which can wait (turning them
  // on is in push.spec.ts and home.spec.ts).
  await expect(page.getByRole('button', { name: 'Attiva le notifiche' })).toBeVisible();
  await page.getByRole('button', { name: 'Più tardi' }).click();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });

  // The phone is the same person: in the computer's own chat, what it
  // writes and what the computer answers are both "mine".
  await page.locator('.chat-row').filter({ hasText: 'Appunti' }).click();
  await expect(page.locator('.turn.mine .bubble').filter({ hasText: 'scritto prima del telefono' })).toBeVisible();
  const field = page.getByLabel('Messaggio per Appunti');
  await field.fill('ciao dal telefono');
  await field.press('Enter');
  await expect(page.locator('.turn.mine .bubble').filter({ hasText: 'ciao dal computer' })).toBeVisible({
    timeout: 30_000,
  });
  await expect(page.locator('.turn:not(.mine)')).toHaveCount(0);
  expect(await computer.done).toBe(0);
  await page.getByRole('button', { name: 'Torna alle chat' }).click();

  // Both devices are listed; this one signs itself out and is empty again.
  await page.getByRole('button', { name: /Apri profilo e impostazioni/ }).click();
  await page.getByRole('navigation', { name: 'Categorie' }).getByRole('button', { name: /^Dispositivi/ }).click();
  await expect(page.locator('.device')).toHaveCount(2);
  await expect(page.locator('.device').filter({ hasText: 'PC' })).toBeVisible();
  const unlink = page.getByRole('button', { name: /[Ss]collega questo telefono/ });
  await unlink.click();
  await expect(page.getByRole('alert')).toContainText('Tocca ancora per confermare');
  await unlink.click();
  await expect(page.getByRole('heading', { name: 'Trillo sul telefono' })).toBeVisible({ timeout: 60_000 });

  expect(errors).toEqual([]);
});

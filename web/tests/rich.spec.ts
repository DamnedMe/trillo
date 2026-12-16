import { expect, test, type Browser, type Page } from '@playwright/test';

import { secret } from './computer';

// The smallest picture there is: one transparent pixel.
const PIXEL = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==',
  'base64',
);

/** Collects what must stay empty: script errors, and what the security policy blocks. */
function watch(page: Page): string[] {
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });
  return errors;
}

/** A PDF of two pages, 200 x 100 points, with a black square in the middle of each. */
function samplePdf(): Buffer {
  // A black square in the middle, and a line of text above it.
  const content = '80 30 40 40 re f BT /F1 10 Tf 10 82 Td (Ciao Trillo) Tj ET';
  const page = '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Font << /F1 6 0 R >> >> >>';
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>',
    page,
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
    page,
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ];
  let pdf = '%PDF-1.4\n';
  const offsets: number[] = [];
  objects.forEach((body, i) => {
    offsets.push(pdf.length);
    pdf += `${i + 1} 0 obj\n${body}\nendobj\n`;
  });
  const xref = pdf.length;
  pdf += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  for (const offset of offsets) pdf += `${String(offset).padStart(10, '0')} 00000 n \n`;
  pdf += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(pdf, 'latin1');
}

/** A phone of its own (nothing shared with the others), signed up as `name`. */
async function phone(browser: Browser, baseURL: string, name: string): Promise<Page> {
  const context = await browser.newContext({ baseURL, permissions: ['microphone'] });
  const page = await context.newPage();
  await page.goto('/');
  await page.getByRole('button', { name: 'Entra con il codice del team' }).click({ timeout: 60_000 });
  await page.getByLabel('Il tuo nome').fill(name);
  await page.getByLabel('Codice del team').fill(secret!);
  await page.getByRole('button', { name: 'Entra', exact: true }).click();
  await expect(page.getByRole('tablist', { name: 'Sezioni' })).toBeVisible({ timeout: 60_000 });
  return page;
}

/** Drags a message to the left with a finger, as far as `px`, and lets go. */
async function swipeLeft(page: Page, bubble: ReturnType<Page['locator']>, px: number) {
  const box = (await bubble.boundingBox())!;
  const y = box.y + box.height / 2;
  const x = box.x + box.width - 8;
  const cdp = await page.context().newCDPSession(page);
  const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd', at: number) =>
    cdp.send('Input.dispatchTouchEvent', {
      type,
      touchPoints: type === 'touchEnd' ? [] : [{ x: at, y }],
    });
  await touch('touchStart', x);
  for (let step = 1; step <= 8; step++) await touch('touchMove', x - (px * step) / 8);
  await touch('touchEnd', x - px);
  await cdp.detach();
}

/** Opens what can be done with a message: the long press of a phone. */
async function longPress(page: Page, bubble: ReturnType<Page['locator']>) {
  await bubble.click({ button: 'right' });
  await expect(page.getByRole('dialog')).toBeVisible();
}

test('two phones exchange everything a chat can hold', async ({ browser, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  test.setTimeout(300_000);

  // Names of this run only: the test server keeps the people of earlier runs.
  const run = Date.now().toString(36);
  const annaName = `Anna ${run}`;
  const brunoName = `Bruno ${run}`;
  const anna = await phone(browser, baseURL!, annaName);
  const bruno = await phone(browser, baseURL!, brunoName);
  const errors = [...[anna, bruno].map(watch)];

  // Anna writes to Bruno.
  await anna.getByRole('button', { name: 'Nuova chat o gruppo' }).click();
  await anna.locator('.person').filter({ hasText: brunoName }).click();
  const annaField = anna.getByLabel(`Messaggio per ${brunoName}`);
  await annaField.fill('ciao Bruno');
  await annaField.press('Enter');
  await expect(anna.locator('.turn.mine .bubble')).toHaveText('ciao Bruno');

  // Bruno answers that very message, and likes it.
  await bruno.locator('.chat-row').filter({ hasText: annaName }).click({ timeout: 30_000 });
  const first = bruno.locator('.turn:not(.mine) .bubble').filter({ hasText: 'ciao Bruno' });
  await longPress(bruno, first);
  await bruno.getByRole('button', { name: 'Rispondi', exact: true }).click();
  await expect(bruno.locator('.context')).toContainText('Rispondi a Anna');
  const brunoField = bruno.getByLabel(`Messaggio per ${annaName}`);
  await brunoField.fill('ciao Anna');
  await brunoField.press('Enter');
  const answer = anna.locator('.turn:not(.mine) .bubble').filter({ hasText: 'ciao Anna' });
  await expect(answer.locator('.quote')).toContainText('ciao Bruno', { timeout: 30_000 });
  await expect(answer.locator('.quote b')).toHaveText('Tu');

  // Anna answers back by dragging Bruno's message to the left. A short drag
  // only slides it back; a long one answers, and nothing else opens.
  await swipeLeft(anna, answer, 24);
  await expect(anna.locator('.context')).toHaveCount(0);
  await swipeLeft(anna, answer, 90);
  await expect(anna.locator('.context')).toContainText('Rispondi a Bruno');
  await expect(anna.getByRole('dialog')).toHaveCount(0);
  await expect(answer).not.toHaveAttribute('style', /translate/);
  await anna.getByRole('button', { name: 'Lascia la risposta' }).click();

  await longPress(bruno, first);
  await bruno.getByRole('button', { name: 'Reagisci con 👍' }).click();
  const liked = anna.locator('.reaction');
  await expect(liked).toHaveText('👍1', { timeout: 30_000 });
  await expect(liked).toHaveAttribute('aria-pressed', 'false');
  // A tap on a reaction joins it.
  await liked.click();
  await expect(bruno.locator('.reaction')).toHaveText('👍2', { timeout: 30_000 });

  // Anna changes her words: Bruno sees the new ones, marked as changed.
  await longPress(anna, anna.locator('.turn.mine .bubble').filter({ hasText: 'ciao Bruno' }));
  await anna.getByRole('button', { name: 'Modifica', exact: true }).click();
  await expect(annaField).toHaveValue('ciao Bruno');
  await annaField.fill('ciao Bruno, ci sei?');
  await anna.getByRole('button', { name: 'Salva la modifica' }).click();
  await expect(bruno.locator('.turn:not(.mine) .bubble').first()).toHaveText('ciao Bruno, ci sei?', { timeout: 30_000 });
  await expect(bruno.locator('.turn:not(.mine) .meta').first()).toContainText('modificato');

  // A picture shows by itself; a file waits for a tap and comes back whole.
  const send = async (choice: string, files: { name: string; mimeType: string; buffer: Buffer }[]) => {
    await anna.getByRole('button', { name: /^Allega/ }).click();
    const chooser = anna.waitForEvent('filechooser');
    await anna.getByRole('button', { name: choice, exact: true }).click();
    const opened = await chooser;
    // Pictures and videos open the gallery: the phone is told what to show.
    if (choice === 'Foto e video') {
      expect(await opened.element().getAttribute('accept')).toBe('image/*,video/*');
      expect(opened.isMultiple()).toBe(true);
    }
    await opened.setFiles(files);
  };
  await send('Foto e video', [{ name: 'punto.png', mimeType: 'image/png', buffer: PIXEL }]);
  const picture = bruno.locator('.picture img');
  await expect(picture).toBeVisible({ timeout: 30_000 });
  expect(await picture.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(1);
  await picture.click();
  await expect(bruno.getByRole('dialog', { name: 'punto.png' })).toBeVisible();
  // The phone's own "back" closes the picture and stays in the chat.
  await bruno.goBack();
  await expect(bruno.getByRole('dialog')).toHaveCount(0);
  await expect(brunoField).toBeVisible();

  const notes = 'Appunti della riunione\n'.repeat(40);
  await send('Documento', [{ name: 'appunti.txt', mimeType: 'text/plain', buffer: Buffer.from(notes) }]);
  // A text file opens in the reader, without being saved...
  const card = bruno.getByRole('button', { name: 'Apri appunti.txt' });
  await expect(card).toContainText('cifrato', { timeout: 30_000 });
  await card.click();
  const reader = bruno.getByRole('dialog', { name: 'appunti.txt' });
  await expect(reader.locator('.doc-text')).toContainText('Appunti della riunione');
  await expect(reader).toContainText('Testo · 40 righe');
  // ...and is saved from there.
  const download = bruno.waitForEvent('download');
  await reader.getByRole('button', { name: 'Scarica il documento' }).click();
  const saved = await download;
  expect(saved.suggestedFilename()).toBe('appunti.txt');
  const stream = await saved.createReadStream();
  const chunks: Buffer[] = [];
  for await (const chunk of stream) chunks.push(chunk as Buffer);
  expect(Buffer.concat(chunks).toString()).toBe(notes);
  await bruno.goBack();
  await expect(bruno.getByRole('dialog')).toHaveCount(0);

  // A CSV opens as a table, numbers aligned right.
  const csv = 'Persona;Ore;Nota\nGiulia;32;"Analisi; prima parte"\nMarco;28;Design\n';
  await send('Documento', [{ name: 'ore.csv', mimeType: 'text/csv', buffer: Buffer.from(csv) }]);
  await bruno.getByRole('button', { name: 'Apri ore.csv' }).click({ timeout: 30_000 });
  const sheet = bruno.getByRole('dialog', { name: 'ore.csv' });
  await expect(sheet).toContainText('CSV · 2 righe · 3 colonne');
  await expect(sheet.locator('th')).toHaveText(['Persona', 'Ore', 'Nota']);
  await expect(sheet.locator('tbody tr').first().locator('td')).toHaveText(['Giulia', '32', 'Analisi; prima parte']);
  await expect(sheet.locator('tbody td.num')).toHaveText(['32', '28']);
  // Nothing selected: the copy button takes the whole table, as a
  // spreadsheet pastes it.
  await bruno.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await sheet.getByRole('button', { name: 'Copia il testo' }).click();
  await expect(sheet.getByRole('status')).toHaveText('Testo copiato');
  expect(await bruno.evaluate(() => navigator.clipboard.readText())).toBe(
    'Persona\tOre\tNota\nGiulia\t32\tAnalisi; prima parte\nMarco\t28\tDesign',
  );
  await bruno.goBack();
  await expect(bruno.getByRole('dialog')).toHaveCount(0);
  // The arrow on the bubble downloads it without opening it.
  const arrow = bruno.getByRole('button', { name: 'Scarica ore.csv senza aprirlo' });
  const fetched = bruno.waitForEvent('download');
  await arrow.click();
  expect((await fetched).suggestedFilename()).toBe('ore.csv');
  await expect(bruno.getByRole('button', { name: 'ore.csv scaricato: scaricalo di nuovo' })).toBeVisible();
  await expect(bruno.getByRole('dialog')).toHaveCount(0);

  // A PDF: its pages are drawn on the phone, by the reader of its own.
  await send('Documento', [{ name: 'preventivo.pdf', mimeType: 'application/pdf', buffer: samplePdf() }]);
  await bruno.getByRole('button', { name: 'Apri preventivo.pdf' }).click({ timeout: 30_000 });
  const pdf = bruno.getByRole('dialog', { name: 'preventivo.pdf' });
  await expect(pdf).toContainText('PDF · 2 pagine');
  await expect(pdf.locator('.doc-where')).toHaveText('Pagina 1 di 2');
  // The black square in the middle of the first page, on white paper.
  const page1 = pdf.getByRole('img', { name: 'Pagina 1' });
  await expect
    .poll(() =>
      page1.evaluate((canvas: HTMLCanvasElement) => {
        if (canvas.width === 0) return 'vuota';
        const paint = canvas.getContext('2d')!;
        const corner = paint.getImageData(1, 1, 1, 1).data;
        const middle = paint.getImageData(canvas.width / 2, canvas.height / 2, 1, 1).data;
        return `${corner[0]},${middle[0]}`;
      }),
    )
    .toBe('255,0');
  // Its text lies over the drawing, where it is printed, to be selected.
  const words = pdf.locator('.doc-words').first();
  await expect(words).toHaveText('Ciao Trillo');
  const box = await words.locator('span').first().evaluate((span) => {
    const s = (span as HTMLElement).style;
    return [parseFloat(s.left), parseFloat(s.top)];
  });
  expect(box[0]).toBeCloseTo(5, 0);
  expect(box[1]).toBeGreaterThan(5);
  expect(box[1]).toBeLessThan(15);
  await words.evaluate((layer) => {
    const range = document.createRange();
    range.selectNodeContents(layer);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
  });
  await pdf.getByRole('button', { name: 'Copia il testo' }).click();
  await expect(pdf.getByRole('status')).toHaveText('Selezione copiata');
  expect(await bruno.evaluate(() => navigator.clipboard.readText())).toBe('Ciao Trillo');
  await pdf.getByRole('button', { name: 'Ingrandisci' }).click();
  await expect(pdf.getByRole('button', { name: 'Adatta allo schermo' })).toHaveText('125%');
  await bruno.goBack();
  await expect(bruno.getByRole('dialog')).toHaveCount(0);

  // A voice message: recorded on one phone, played on the other.
  await anna.getByRole('button', { name: 'Registra un messaggio vocale' }).click();
  await expect(anna.getByRole('timer')).toHaveText('0:02', { timeout: 15_000 });
  await anna.getByRole('button', { name: 'Invia il messaggio vocale' }).click();
  const play = bruno.getByRole('button', { name: /^Ascolta il messaggio vocale, 0:0[1-3]$/ });
  await expect(play).toBeVisible({ timeout: 30_000 });
  await play.click();
  await expect(bruno.getByRole('button', { name: 'Ferma il messaggio vocale' })).toBeVisible();
  // It ends by itself, having moved along its bars.
  await expect(bruno.locator('.wave .done').first()).toBeVisible();
  await expect(play).toBeVisible({ timeout: 15_000 });

  // A poll of Anna's; Bruno votes, changes his mind, and both see the count.
  await anna.getByRole('button', { name: /^Allega/ }).click();
  await anna.getByRole('button', { name: 'Sondaggio', exact: true }).click();
  await anna.getByLabel('Domanda', { exact: true }).fill('Dove pranziamo?');
  await anna.getByLabel('Risposta 1', { exact: true }).fill('Trattoria');
  await anna.getByLabel('Risposta 2', { exact: true }).fill('Panino al parco');
  await anna.getByRole('button', { name: 'Crea sondaggio' }).click();
  await expect(anna.getByRole('dialog')).toHaveCount(0);
  const vote = (page: Page, option: string) => page.locator('.poll-option').filter({ hasText: option });
  // The results stay hidden until one has voted.
  await expect(anna.locator('.poll')).toContainText('Vota per vedere i risultati', { timeout: 30_000 });
  await expect(anna.locator('.poll-count')).toHaveCount(0);
  await vote(bruno, 'Trattoria').click({ timeout: 30_000 });
  await expect(vote(bruno, 'Trattoria').locator('.poll-count')).toHaveText('100%');
  await vote(bruno, 'Panino al parco').click();
  await expect(vote(bruno, 'Panino al parco')).toHaveAttribute('aria-pressed', 'true');
  // Anna votes too, and now sees Bruno's choice next to hers.
  await vote(anna, 'Trattoria').click();
  await expect(vote(anna, 'Panino al parco').locator('.poll-count')).toHaveText('50%', { timeout: 30_000 });
  await expect(vote(anna, 'Trattoria').locator('.poll-count')).toHaveText('50%');
  await expect(anna.locator('.poll')).toContainText('2 persone hanno votato');
  await expect(anna.locator('.poll-faces .avatar')).toHaveCount(2);

  // Bruno deletes Anna's poll for himself: gone from his phone, still on hers.
  await longPress(bruno, bruno.locator('.bubble[data-kind="poll"]'));
  await bruno.getByRole('button', { name: 'Elimina', exact: true }).click();
  await expect(bruno.getByRole('dialog').getByRole('button', { name: 'Elimina per tutti' })).toHaveCount(0);
  await bruno.getByRole('dialog').getByRole('button', { name: 'Elimina per me' }).click();
  await expect(bruno.locator('.poll')).toHaveCount(0);
  await expect(anna.locator('.poll')).toHaveCount(1);

  // A meeting of Bruno's: Anna says yes from the chat and finds it in her calendar.
  await bruno.getByRole('button', { name: /^Allega/ }).click();
  await bruno.getByRole('button', { name: 'Riunione', exact: true }).click();
  await bruno.getByLabel('Titolo', { exact: true }).fill('Punto sul preventivo');
  const tomorrow = new Date(Date.now() + 24 * 60 * 60_000);
  const two = (n: number) => String(n).padStart(2, '0');
  await bruno
    .getByLabel('Giorno', { exact: true })
    .fill(`${tomorrow.getFullYear()}-${two(tomorrow.getMonth() + 1)}-${two(tomorrow.getDate())}`);
  await bruno.getByLabel('Dalle', { exact: true }).fill('10:00');
  await bruno.getByLabel('Alle', { exact: true }).fill('10:30');
  await bruno.getByRole('button', { name: 'Crea riunione' }).click();
  await expect(bruno.getByRole('dialog')).toHaveCount(0);
  const invite = anna.locator('.event-card').filter({ hasText: 'Punto sul preventivo' });
  await expect(invite).toContainText('Domani · 10:00–10:30', { timeout: 30_000 });
  await invite.getByRole('radio', { name: 'Sì' }).click();
  await expect(invite.getByRole('radio', { name: 'Sì' })).toHaveAttribute('aria-checked', 'true');
  await expect(bruno.locator('.event-card')).toContainText('1 sì', { timeout: 30_000 });

  await anna.getByRole('button', { name: 'Torna alle chat' }).click();
  await anna.getByRole('tab', { name: 'Calendario' }).click();
  // Tomorrow is under today in the list; on a Sunday it is in the next week.
  const row = anna.locator('.agenda-row').filter({ hasText: 'Punto sul preventivo' });
  if ((await anna.evaluate(() => new Date().getDay())) === 0) {
    await anna.getByRole('button', { name: 'Settimana successiva' }).click();
    await anna.getByRole('button', { name: /^Domani/ }).click();
  }
  await expect(row).toContainText('Partecipi');
  await row.click();
  await expect(anna.getByRole('dialog', { name: 'Punto sul preventivo' })).toContainText(brunoName);
  await anna.getByRole('button', { name: 'Chiudi', exact: true }).last().click();
  // Bruno calls it off: Anna's calendar says so by itself.
  await longPress(bruno, bruno.locator('.bubble[data-kind="event"]'));
  await bruno.getByRole('button', { name: 'Annulla la riunione' }).click();
  await expect(row).toContainText('Annullata', { timeout: 30_000 });

  // Bruno forwards Anna's words to a group; then Anna takes them back in the chat.
  await anna.getByRole('tab', { name: /^Chat/ }).click();
  await anna.getByRole('button', { name: 'Nuova chat o gruppo' }).click();
  await anna.getByRole('radio', { name: 'Gruppo' }).click();
  await anna.locator('.person').filter({ hasText: brunoName }).click();
  await anna.locator('#nome-gruppo').fill(`Gruppo ${run}`);
  await anna.getByRole('button', { name: /^Crea il gruppo/ }).click();
  await expect(anna.getByRole('heading', { name: `Gruppo ${run}` })).toBeVisible({ timeout: 30_000 });

  await longPress(bruno, bruno.locator('.turn:not(.mine) .bubble').first());
  await bruno.getByRole('button', { name: 'Inoltra', exact: true }).click();
  await bruno.getByRole('dialog').getByRole('button', { name: new RegExp(`Gruppo ${run}`) }).click({ timeout: 30_000 });
  const forwarded = anna.locator('.turn:not(.mine) .bubble').filter({ hasText: 'ciao Bruno, ci sei?' });
  await expect(forwarded.locator('.forwarded')).toHaveText(`Inoltrato da ${annaName}`, { timeout: 30_000 });

  await anna.getByRole('button', { name: 'Torna alle chat' }).click();
  // By its title: the group's row can still say "Hai aggiunto Bruno…" for a moment.
  await anna.locator('.chat-row').filter({ has: anna.locator('b', { hasText: brunoName }) }).click();
  await longPress(anna, anna.locator('.turn.mine .bubble').filter({ hasText: 'ciao Bruno, ci sei?' }));
  await anna.getByRole('button', { name: 'Elimina', exact: true }).click();
  await anna.getByRole('dialog').getByRole('button', { name: 'Elimina per tutti' }).click();
  await expect(bruno.locator('.turn:not(.mine) .bubble').first()).toHaveText('Messaggio eliminato', { timeout: 30_000 });

  // In the list, a long press pins a chat and silences it.
  await bruno.getByRole('button', { name: 'Torna alle chat' }).click();
  await bruno.locator('.chat-row').filter({ has: bruno.locator('b', { hasText: annaName }) }).click({ button: 'right' });
  await bruno.getByRole('button', { name: 'Fissa in alto', exact: true }).click();
  await expect(bruno.locator('.chat-row').first()).toContainText(annaName);
  await expect(bruno.locator('.chat-row').first().getByRole('img', { name: 'Fissata in alto' })).toBeVisible();

  // Archived, it goes under «Archiviate», and comes back from there.
  const annaRow = bruno.locator('.chat-row').filter({ has: bruno.locator('b', { hasText: annaName }) });
  await annaRow.click({ button: 'right' });
  await bruno.getByRole('button', { name: 'Archivia', exact: true }).click();
  await expect(annaRow).toHaveCount(0);
  // The row can be hidden from the settings, and shown again.
  const archivedSwitch = async () => {
    await bruno.getByRole('button', { name: /Apri profilo e impostazioni/ }).click();
    await bruno.getByRole('navigation', { name: 'Categorie' }).getByRole('button', { name: /^Aspetto/ }).click();
    await bruno.getByRole('switch', { name: /Riga «Archiviate»/ }).click();
    await bruno.getByRole('button', { name: 'Torna indietro' }).click();
    await bruno.getByRole('button', { name: 'Torna indietro' }).click();
  };
  await expect(bruno.locator('.archive-row')).toBeVisible();
  await archivedSwitch();
  await expect(bruno.locator('.archive-row')).toHaveCount(0);
  await archivedSwitch();
  await bruno.locator('.archive-row').click();
  await expect(annaRow).toBeVisible();
  await annaRow.click({ button: 'right' });
  await bruno.getByRole('button', { name: "Togli dall'archivio", exact: true }).click();
  await bruno.getByRole('button', { name: 'Torna alle chat' }).click();
  await expect(annaRow).toBeVisible();

  // Deleted for Bruno: gone from his list, still there for Anna.
  await annaRow.click({ button: 'right' });
  await bruno.getByRole('button', { name: 'Elimina per me', exact: true }).click();
  await bruno.getByRole('dialog').getByRole('button', { name: 'Elimina per me' }).click();
  await expect(annaRow).toHaveCount(0);
  await anna.getByRole('button', { name: 'Torna alle chat' }).click();
  await expect(anna.locator('.chat-row').filter({ has: anna.locator('b', { hasText: brunoName }) })).toBeVisible();

  expect(errors.flat()).toEqual([]);
});

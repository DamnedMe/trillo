import { expect, test } from '@playwright/test';

import { secret, startComputer } from './computer';

test('a browser is linked to a computer by its code and writes as the same person', async ({ page, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  // The first build of the computer can take minutes.
  test.setTimeout(600_000);

  const computer = startComputer(baseURL!, true);
  const person = await computer.said('pronto');
  const code = await computer.said('collega');

  await page.goto('/?prova');
  await page.waitForFunction(() => 'trilloProva' in globalThis);

  // The phone reads the code, shows six digits, and waits for the yes.
  const digits = await page.evaluate(
    async ([server, qr]) => (await trilloProva.call('link_begin', { server: server!, code: qr!, device_name: 'Telefono di prova' })).code,
    [baseURL, code],
  );
  expect(digits).toMatch(/^\d{3} \d{3}$/);
  expect(await computer.said('codice')).toBe(digits);

  const account = await page.evaluate(async () => {
    for (;;) {
      const answer = await trilloProva.call('link_collect');
      if (answer.state === 'linked') return answer.account;
      if (answer.state === 'refused') throw new Error('rifiutato');
      await new Promise((wait) => setTimeout(wait, 250));
    }
  });
  expect(account.user_id).toBe(person);
  expect(account).not.toHaveProperty('token');

  // First the chats so far, which the computer leaves sealed for this
  // phone alone; until they came, the phone reads nothing else.
  const history = await page.evaluate(async () => {
    const waiting = (await trilloProva.call('history_state')).waiting;
    const early = await trilloProva.call('sync');
    for (;;) {
      const taken = await trilloProva.call('history_take');
      if (taken.state === 'done') {
        return { waiting, early, taken, after: (await trilloProva.call('history_state')).waiting };
      }
      await new Promise((wait) => setTimeout(wait, 250));
    }
  });
  expect(history.waiting).toBe(true);
  expect(history.early).toEqual([]);
  expect(history.after).toBe(false);
  expect(history.taken).toMatchObject({ state: 'done', messages: Number(await computer.said('cronologia')) });

  // The computer lets the phone into its chat; what the phone writes there
  // is the same person's, and the computer's answer comes back by itself.
  const chat = await page.evaluate(async () => {
    const heard = new Promise<string>((resolve) => {
      trilloProva.listen((notice) => {
        if (notice.event !== 'updates') return;
        for (const update of notice.updates) {
          if (update.type === 'message' && update.message.content.text === 'ciao dal computer') {
            resolve(update.message.sender);
          }
        }
      });
    });
    let notes: string | undefined;
    while (!notes) {
      await trilloProva.call('sync');
      notes = (await trilloProva.call('chats')).find((c) => c.title === 'Appunti')?.id;
      if (!notes) await new Promise((wait) => setTimeout(wait, 250));
    }
    const before = (await trilloProva.call('messages', { chat: notes })).map((m) => m.content.text);
    await trilloProva.call('send_text', { chat: notes, text: 'ciao dal telefono' });
    return { before, answeredBy: await heard, devices: await trilloProva.call('devices') };
  });
  expect(chat.answeredBy).toBe(person);
  // What was written before the phone came is there: it came with the
  // history, the server never had it for this device.
  expect(chat.before).toContain('scritto prima del telefono');
  expect(await computer.done).toBe(0);

  expect(chat.devices.map((d) => [d.name, d.current])).toEqual([
    ['PC', false],
    ['Telefono di prova', true],
  ]);
});

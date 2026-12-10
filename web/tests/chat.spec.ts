import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

import { expect, test } from '@playwright/test';

import type { EngineClient } from '../src/engine/client';

const secret = process.env.TRILLO_TEST_SECRET;
const root = fileURLToPath(new URL('../..', import.meta.url));

declare global {
  // Set by the page when its address has `?prova` (see src/main.tsx).
  var trilloProva: EngineClient;
}

/** Starts the computer of the test and waits for its user id. */
function startComputer(server: string): { ready: Promise<string>; done: Promise<number | null> } {
  const peer = spawn('cargo', ['run', '-q', '-p', 'trillo-core', '--example', 'peer', '--', server, secret!], {
    cwd: root,
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  let out = '';
  const ready = new Promise<string>((resolve, reject) => {
    peer.stdout.on('data', (chunk: Buffer) => {
      out += chunk.toString();
      const found = /^pronto (\S+)$/m.exec(out);
      if (found) resolve(found[1]!);
    });
    peer.on('exit', (code) => reject(new Error(`il computer di prova è uscito (${code}) prima di essere pronto`)));
  });
  const done = new Promise<number | null>((resolve) => peer.on('exit', resolve));
  return { ready, done };
}

test('a browser signs up and chats, encrypted, with a computer', async ({ page, baseURL }) => {
  test.skip(!secret, 'TRILLO_TEST_SECRET non impostato');
  // The first build of the computer can take minutes.
  test.setTimeout(600_000);

  const computer = startComputer(baseURL!);
  const computerId = await computer.ready;

  await page.goto('/?prova');
  await page.waitForFunction(() => 'trilloProva' in globalThis);

  const account = await page.evaluate(
    ([server, teamSecret]) =>
      trilloProva.call('register', {
        server: server!,
        team_secret: teamSecret!,
        display_name: 'Telefono di prova',
        device_name: 'Browser',
      }),
    [baseURL, secret],
  );
  expect(account.user_id).toBeTruthy();
  expect(account).not.toHaveProperty('token');

  // The phone writes first; the answer must arrive by itself, pushed by
  // the live connection.
  const answer = await page.evaluate(async (other) => {
    const heard = new Promise<string>((resolve) => {
      trilloProva.listen((notice) => {
        if (notice.event !== 'updates') return;
        for (const update of notice.updates) {
          if (update.type === 'message' && update.message.sender === other) resolve(update.message.content.text ?? '');
        }
      });
    });
    await trilloProva.call('refresh_users');
    const chat = await trilloProva.call('open_direct', { user: other });
    await trilloProva.call('send_text', { chat, text: 'ciao dal telefono' });
    return { chat, text: await heard };
  }, computerId);
  expect(answer.text).toBe('ciao dal computer');
  expect(await computer.done).toBe(0);

  // Closed and opened again, the browser still has its account and the chat.
  await page.goto('/?prova');
  await page.waitForFunction(() => 'trilloProva' in globalThis);
  const again = await page.evaluate(async (chat) => {
    const found = await trilloProva.call('open');
    const messages = await trilloProva.call('messages', { chat });
    return { user: found?.user_id, texts: messages.map((m) => m.content.text) };
  }, answer.chat);
  expect(again.user).toBe(account.user_id);
  expect(again.texts).toEqual(expect.arrayContaining(['ciao dal telefono', 'ciao dal computer']));
});

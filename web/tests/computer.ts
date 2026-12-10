import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

export const secret = process.env.TRILLO_TEST_SECRET;
const root = fileURLToPath(new URL('../..', import.meta.url));

/** The computer of a test: `crates/trillo-core/examples/peer.rs`. */
export interface Computer {
  /** Waits for a line `<word> <value>` on its output and gives the value. */
  said(word: string): Promise<string>;
  /** Its exit code, once it has finished. */
  done: Promise<number | null>;
}

/** Starts the computer; with `link` it is one that links a phone. */
export function startComputer(server: string, link = false): Computer {
  const args = ['run', '-q', '-p', 'trillo-core', '--example', 'peer', '--', server, secret!];
  if (link) args.push('collega');
  const peer = spawn('cargo', args, { cwd: root, stdio: ['ignore', 'pipe', 'inherit'] });
  let out = '';
  let exited: number | null | undefined;
  const waiting: (() => void)[] = [];
  const wake = () => waiting.splice(0).forEach((check) => check());
  peer.stdout.on('data', (chunk: Buffer) => {
    out += chunk.toString();
    wake();
  });
  const done = new Promise<number | null>((resolve) =>
    peer.on('exit', (code) => {
      exited = code;
      resolve(code);
      wake();
    }),
  );
  const said = (word: string) =>
    new Promise<string>((resolve, reject) => {
      const check = () => {
        const found = new RegExp(`^${word} (.+)$`, 'm').exec(out);
        if (found) resolve(found[1]!);
        else if (exited !== undefined) reject(new Error(`il computer di prova è uscito (${exited}) senza dire "${word}"`));
        else waiting.push(check);
      };
      check();
    });
  return { said, done };
}

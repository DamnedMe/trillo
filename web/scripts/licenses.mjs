// Adds to dist/licenze.txt the licences of the libraries the page is built
// from: they ask that their text travels with every copy. Run by
// `npm run build`, after Vite.

import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const lock = JSON.parse(readFileSync('package-lock.json', 'utf8'));
const sections = [];
for (const [path, entry] of Object.entries(lock.packages)) {
  // Not the app itself, not the tools that only build or test it, not the
  // fonts (their licence opens the file) and not bare type declarations.
  if (!path || entry.dev || entry.optional || /node_modules\/(@fontsource-variable|@types)\//.test(path)) continue;
  if (!existsSync(path)) continue;
  const about = JSON.parse(readFileSync(join(path, 'package.json'), 'utf8'));
  const file = readdirSync(path).find((name) => /^(licen[cs]e|copying)/i.test(name));
  const text = file ? readFileSync(join(path, file), 'utf8').trim() : `Licenza: ${about.license}`;
  sections.push(`=== ${about.name} ${about.version} (${about.license ?? 'licenza nel testo'}) ===\n\n${text}\n`);
}
if (sections.length === 0) throw new Error('nessuna libreria trovata: manca npm ci?');

const out = 'dist/licenze.txt';
const fonts = readFileSync(out, 'utf8').trimEnd();
writeFileSync(
  out,
  `${fonts}\n\n\n${'='.repeat(60)}\nLe librerie da cui la pagina è costruita, ognuna con la sua licenza.\n${'='.repeat(60)}\n\n${sections.join('\n\n')}`,
);
console.log(`licenze.txt: ${sections.length} librerie`);

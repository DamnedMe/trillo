// Draws the app's icons (public/icone/*.png) from the logo, with the
// browser the tests already use. Run by hand when the logo changes:
//   node scripts/icons.mjs
// The PNG files are kept in the repository: a build needs no browser.
import { mkdir, writeFile } from 'node:fs/promises';
import { chromium } from 'playwright';

const BUBBLE =
  'M64 30c-21 0-36 13-36 30 0 9 4 16 11 22l-4 14 15-8c4 1 9 2 14 2 21 0 36-13 36-30S85 30 64 30Z';

/** The logo on the app's light background, with room around it: phones
 * cut icons into circles and rounded squares of their own. */
const full = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 160 160">
  <rect width="160" height="160" fill="#E9ECF5"/>
  <g transform="translate(16 15)">
    <path d="${BUBBLE}" fill="#DB2777" opacity=".9" transform="translate(-8 6)"/>
    <path d="${BUBBLE}" fill="#F9A8D4" opacity=".55" transform="translate(8 -5)"/>
    <path d="${BUBBLE}" fill="#18181B"/>
    <circle cx="50" cy="60" r="5.5" fill="#fff"/><circle cx="64" cy="60" r="5.5" fill="#fff"/><circle cx="78" cy="60" r="5.5" fill="#fff"/>
  </g>
</svg>`;

/** The small mark Android puts in the status bar: only its shape counts,
 * the phone colours it. */
const mark = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="20 22 88 82">
  <mask id="m"><rect x="0" y="0" width="128" height="128" fill="#fff"/>
    <circle cx="50" cy="60" r="6" fill="#000"/><circle cx="64" cy="60" r="6" fill="#000"/><circle cx="78" cy="60" r="6" fill="#000"/></mask>
  <path d="${BUBBLE}" fill="#fff" mask="url(#m)"/>
</svg>`;

const icons = [
  { file: '192.png', size: 192, svg: full },
  { file: '512.png', size: 512, svg: full },
  { file: 'apple-180.png', size: 180, svg: full },
  { file: 'segno-96.png', size: 96, svg: mark, clear: true },
];

const out = new URL('../public/icone/', import.meta.url);
await mkdir(out, { recursive: true });
const browser = await chromium.launch(
  process.env.TRILLO_CHROMIUM ? { executablePath: process.env.TRILLO_CHROMIUM } : {},
);
for (const icon of icons) {
  const page = await browser.newPage({ viewport: { width: icon.size, height: icon.size }, deviceScaleFactor: 1 });
  await page.setContent(
    `<style>html,body{margin:0;background:transparent}svg{display:block;width:${icon.size}px;height:${icon.size}px}</style>${icon.svg}`,
  );
  await writeFile(new URL(icon.file, out), await page.screenshot({ omitBackground: icon.clear === true }));
  await page.close();
}
await browser.close();
console.log(`icone: ${icons.map((i) => i.file).join(', ')}`);

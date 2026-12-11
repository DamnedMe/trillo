// Light or dark. `public/tema.js` picks the theme before the first paint;
// this module changes it afterwards and remembers the person's choice.

export type Theme = 'chiaro' | 'scuro';

const KEY = 'trillo-tema';
const BAR = { chiaro: '#E9ECF5', scuro: '#030304' } as const;

export function currentTheme(): Theme {
  return document.documentElement.dataset.tema === 'scuro' ? 'scuro' : 'chiaro';
}

function paint(theme: Theme): void {
  document.documentElement.dataset.tema = theme;
  // The browser's own bars take the colour of the page.
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', BAR[theme]);
}

/** The person's choice: kept for the next visits. */
export function setTheme(theme: Theme): void {
  paint(theme);
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    // No storage (private browsing): the choice lasts until the page closes.
  }
}

function chosen(): boolean {
  try {
    return localStorage.getItem(KEY) !== null;
  } catch {
    return false;
  }
}

/** Until the person chooses, the page follows the phone when it changes. */
export function followPhone(): void {
  paint(currentTheme());
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', (e) => {
    if (!chosen()) paint(e.matches ? 'scuro' : 'chiaro');
  });
}

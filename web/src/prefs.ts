// Small choices of this phone's own, kept in the browser between visits.

const ARCHIVED_ROW = 'trillo-riga-archiviate';

/** Whether the chat list shows the "Archiviate" row at its top (yes, unless turned off). */
export function archivedRow(): boolean {
  try {
    return localStorage.getItem(ARCHIVED_ROW) !== 'no';
  } catch {
    return true;
  }
}

export function setArchivedRow(on: boolean): void {
  try {
    if (on) localStorage.removeItem(ARCHIVED_ROW);
    else localStorage.setItem(ARCHIVED_ROW, 'no');
  } catch {
    // No storage (private browsing): the row stays as it is.
  }
}

// ---- the widgets of the home ------------------------------------------------

/** The widgets the phone can show at the top of the home. */
export const WIDGETS = ['riunione', 'team'] as const;
export type WidgetId = (typeof WIDGETS)[number];

const HOME_WIDGETS = 'trillo-widget';

/** The widgets shown, in their order (all of them, until the person chooses). */
export function homeWidgets(): WidgetId[] {
  try {
    const saved = localStorage.getItem(HOME_WIDGETS);
    if (saved === null) return [...WIDGETS];
    const list: unknown = JSON.parse(saved);
    if (!Array.isArray(list)) return [...WIDGETS];
    const known = list.filter((id): id is WidgetId => (WIDGETS as readonly string[]).includes(id));
    return [...new Set(known)];
  } catch {
    return [...WIDGETS];
  }
}

export function setHomeWidgets(list: WidgetId[]): void {
  try {
    localStorage.setItem(HOME_WIDGETS, JSON.stringify(list));
  } catch {
    // No storage (private browsing): the choice lasts until the page closes.
  }
}

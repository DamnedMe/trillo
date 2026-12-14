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

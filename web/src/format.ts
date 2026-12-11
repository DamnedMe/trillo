// Names, colours and times, written the way the desktop app writes them
// (apps/trillo-desktop/src/chat.rs), so that a person looks the same on
// both.

import type { Presence } from './engine/protocol';

/** "Luca Moretti" → "LM", "anna" → "AN". */
export function initials(name: string): string {
  const words = name.split(/[\s,]+/u).filter((word) => word.length > 0);
  const first = (word: string) => [...word][0]?.toUpperCase() ?? '';
  if (words.length === 0) return '?';
  if (words.length === 1) return [...words[0]!].slice(0, 2).join('').toUpperCase();
  return first(words[0]!) + first(words[words.length - 1]!);
}

/** A stable colour index (0 to 5) for a person or a chat. */
export function hue(id: string): number {
  let h = 5381;
  for (const byte of new TextEncoder().encode(id)) h = (Math.imul(h, 33) ^ byte) >>> 0;
  return h % 6;
}

const hourMinute = new Intl.DateTimeFormat('it-IT', { hour: '2-digit', minute: '2-digit' });
const dayMonth = new Intl.DateTimeFormat('it-IT', { day: 'numeric', month: 'long' });
const dayMonthYear = new Intl.DateTimeFormat('it-IT', { day: 'numeric', month: 'long', year: 'numeric' });
const shortDate = new Intl.DateTimeFormat('it-IT', { day: '2-digit', month: '2-digit' });
const weekday = new Intl.DateTimeFormat('it-IT', { weekday: 'long' });
const WEEKDAYS = ['Dom', 'Lun', 'Mar', 'Mer', 'Gio', 'Ven', 'Sab'];

function startOfDay(ms: number): number {
  const day = new Date(ms);
  day.setHours(0, 0, 0, 0);
  return day.getTime();
}

/** Whole days from the day of `ms` to today (0: today, 1: yesterday). */
export function daysAgo(ms: number, now = Date.now()): number {
  return Math.round((startOfDay(now) - startOfDay(ms)) / 86_400_000);
}

/** "09:41". */
export function clock(ms: number): string {
  return hourMinute.format(ms);
}

/** For the chat list: "09:41" today, "Ieri", the weekday within a week, else the date. */
export function shortTime(ms: number, now = Date.now()): string {
  if (ms <= 0) return '';
  const days = daysAgo(ms, now);
  if (days <= 0) return clock(ms);
  if (days === 1) return 'Ieri';
  if (days <= 6) return WEEKDAYS[new Date(ms).getDay()]!;
  return shortDate.format(ms);
}

/** For the line between two days of a conversation. */
export function dayLabel(ms: number, now = Date.now()): string {
  const days = daysAgo(ms, now);
  if (days <= 0) return 'Oggi';
  if (days === 1) return 'Ieri';
  if (days <= 6) return capital(weekday.format(ms));
  const sameYear = new Date(ms).getFullYear() === new Date(now).getFullYear();
  return (sameYear ? dayMonth : dayMonthYear).format(ms);
}

/** When something starts, seen from now: "Tra 24 min · 11:00", "Domani · 09:30". */
export function startsIn(startMs: number, endMs: number, now = Date.now()): string {
  const at = clock(startMs);
  if (now >= startMs && now < endMs) return `In corso · fino alle ${clock(endMs)}`;
  const minutes = Math.round((startMs - now) / 60_000);
  if (minutes >= 0 && minutes < 60) return `Tra ${Math.max(minutes, 1)} min · ${at}`;
  const days = -daysAgo(startMs, now);
  if (days <= 0) return `Oggi · ${at}`;
  if (days === 1) return `Domani · ${at}`;
  if (days <= 6) return `${capital(weekday.format(startMs))} · ${at}`;
  return `${dayMonth.format(startMs)} · ${at}`;
}

export function capital(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** What a colleague's presence is called. */
export function presenceLabel(presence: Presence): string {
  switch (presence) {
    case 'automatic':
    case 'available':
      return 'Disponibile';
    case 'busy':
      return 'Occupato';
    case 'do_not_disturb':
      return 'Non disturbare';
    case 'away':
      return 'Assente';
    case 'invisible':
      return 'Offline';
  }
}

/** The dot beside an avatar; nobody sees one for who is invisible. */
export function presenceDot(presence: Presence): 'online' | 'busy' | 'away' | null {
  switch (presence) {
    case 'automatic':
    case 'available':
      return 'online';
    case 'busy':
    case 'do_not_disturb':
      return 'busy';
    case 'away':
      return 'away';
    case 'invisible':
      return null;
  }
}

/** Whether somebody can be reached right now. */
export function isOnline(presence: Presence): boolean {
  return presence === 'automatic' || presence === 'available';
}

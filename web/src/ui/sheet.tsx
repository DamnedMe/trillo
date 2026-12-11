// What rises from the bottom over a screen: a few choices, or a short form.

import type { ComponentChildren } from 'preact';
import { useEffect, useRef } from 'preact/hooks';

import { useBackToClose } from './hooks';

export function Sheet({
  title,
  close,
  children,
}: {
  /** What it is about, for who cannot see it. */
  title: string;
  close: () => void;
  children: ComponentChildren;
}) {
  useBackToClose(close);
  const sheet = useRef<HTMLDivElement>(null);
  // Who moves with a keyboard, or listens, starts from the sheet.
  useEffect(() => sheet.current?.focus({ preventScroll: true }), []);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') close();
    };
    addEventListener('keydown', onKey);
    return () => removeEventListener('keydown', onKey);
  }, [close]);

  return (
    <div class="sheet-layer">
      <button type="button" class="scrim fade-in" aria-label="Chiudi" onClick={close} />
      <div class="sheet glass rise" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1} ref={sheet}>
        <span class="grab" aria-hidden="true" />
        {children}
      </div>
    </div>
  );
}

/** One choice of a sheet: an icon and a line. */
export function Choice({
  icon,
  label,
  danger,
  onClick,
}: {
  icon: ComponentChildren;
  label: string;
  danger?: boolean;
  onClick: () => void;
}) {
  return (
    <button type="button" class={`choice press${danger ? ' danger' : ''}`} onClick={onClick}>
      <span class="choice-icon">{icon}</span>
      {label}
    </button>
  );
}

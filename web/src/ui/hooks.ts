import { useEffect, useState } from 'preact/hooks';

import type { State } from '../session';

/** The chat to shake right now: the one a trillo just arrived in. */
export function useRing(ring: State['ring']): string | null {
  const [chat, setChat] = useState<string | null>(null);
  const n = ring?.n;
  useEffect(() => {
    if (!ring) return;
    setChat(ring.chat);
    const timer = setTimeout(() => setChat(null), 600);
    return () => clearTimeout(timer);
    // One shake per trillo, whatever else changes meanwhile.
  }, [n]);
  return chat;
}

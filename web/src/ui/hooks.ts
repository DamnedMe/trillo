import type { RefObject } from 'preact';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';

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

/** Whether the element has come on screen yet: once true, it stays. */
export function useSeen(element: RefObject<Element | null>): boolean {
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    const target = element.current;
    if (!target || seen) return;
    const watcher = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) setSeen(true);
    });
    watcher.observe(target);
    return () => watcher.disconnect();
  }, [element, seen]);
  return seen;
}

/** How long a finger rests before it means "more about this". */
const LONG_PRESS_MS = 450;
/** A finger that travels this far is scrolling, not pressing. */
const SLACK_PX = 10;

/**
 * The handlers of something that answers a long press: the finger held
 * still, or what the device itself calls its menu (the right button of a
 * mouse, the long press of Android). The tap that ends a long press is
 * swallowed, so that it does not also count as a tap.
 */
export function useLongPress(onLong: () => void) {
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const from = useRef({ x: 0, y: 0 });
  const fired = useRef(false);
  const stop = () => clearTimeout(timer.current);
  useEffect(() => stop, []);
  return {
    onPointerDown: (e: PointerEvent) => {
      fired.current = false;
      if (e.pointerType === 'mouse' && e.button !== 0) return;
      from.current = { x: e.clientX, y: e.clientY };
      stop();
      timer.current = setTimeout(() => {
        fired.current = true;
        onLong();
      }, LONG_PRESS_MS);
    },
    onPointerMove: (e: PointerEvent) => {
      if (Math.hypot(e.clientX - from.current.x, e.clientY - from.current.y) > SLACK_PX) stop();
    },
    onPointerUp: stop,
    onPointerCancel: stop,
    onContextMenu: (e: Event) => {
      e.preventDefault();
      stop();
      if (!fired.current) {
        fired.current = true;
        onLong();
      }
    },
    onClickCapture: (e: Event) => {
      if (!fired.current) return;
      fired.current = false;
      e.preventDefault();
      e.stopPropagation();
    },
  };
}

/**
 * While something lies over the screen (a sheet, a picture), the phone's
 * own "back" closes it instead of leaving the screen underneath.
 */
export function useBackToClose(close: () => void): void {
  const latest = useRef(close);
  latest.current = close;
  // With the very drawing, not a moment later: a "back" pressed at once
  // must find the step that it is meant to undo.
  useLayoutEffect(() => {
    history.pushState(history.state, '');
    let popped = false;
    const onPop = () => {
      popped = true;
      latest.current();
    };
    addEventListener('popstate', onPop);
    return () => {
      removeEventListener('popstate', onPop);
      // Closed from the screen: the step it took in the history goes too.
      if (!popped) history.back();
    };
  }, []);
}

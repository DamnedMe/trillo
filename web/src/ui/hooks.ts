import type { RefObject } from 'preact';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';

import type { State } from '../session';

/** The chat to shake right now: the one a trillo just arrived in. */
export function useRing(ring: State['ring']): string | null {
  const [chat, setChat] = useState<string | null>(null);
  const n = ring?.n;
  // The trillo already there when the screen mounts has rung before:
  // going back to the list or into a chat must not shake it again.
  const known = useRef(n);
  useEffect(() => {
    if (!ring || n === known.current) return;
    known.current = n;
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

// "Back" steps the app took by itself (see below), still to arrive: the
// browser delivers them a moment later, when something else may already
// lie over the screen. `own` says whether the step now arriving is one.
let ownBacks = 0;
let own = false;
/** What waits for those steps to arrive before taking a step of its own. */
let waiting: (() => void)[] = [];
addEventListener(
  'popstate',
  () => {
    own = ownBacks > 0;
    if (own && --ownBacks === 0) {
      const ready = waiting;
      waiting = [];
      for (const go of ready) go();
    }
  },
  { capture: true },
);

/**
 * While something lies over the screen (a sheet, a picture, a call), the
 * phone's own "back" closes it instead of leaving the screen underneath.
 */
export function useBackToClose(close: () => void): void {
  const latest = useRef(close);
  latest.current = close;
  // With the very drawing, not a moment later: a "back" pressed at once
  // must find the step that it is meant to undo.
  useLayoutEffect(() => {
    let pushed = false;
    let popped = false;
    let gone = false;
    const push = () => {
      if (gone) return;
      history.pushState(history.state, '');
      pushed = true;
    };
    // Unless what was here before is still taking its own step back: a
    // step forward now, and the browser might count that "back" from it.
    if (ownBacks > 0) waiting.push(push);
    else push();
    const onPop = () => {
      // Not a "back" of the person: what just closed is tidying up.
      if (own || !pushed) return;
      popped = true;
      latest.current();
    };
    addEventListener('popstate', onPop);
    return () => {
      gone = true;
      removeEventListener('popstate', onPop);
      // Closed from the screen: the step it took in the history goes too.
      if (pushed && !popped) {
        ownBacks++;
        history.back();
      }
    };
  }, []);
}

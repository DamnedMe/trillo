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

/** How far a message is dragged to the left before letting go answers it. */
const SWIPE_REPLY_PX = 56;
/** How far it can be dragged at all: past the mark it follows less and less. */
const SWIPE_MOST_PX = 84;

/**
 * The handlers of a message answered by dragging it from right to left,
 * as on the phones' own chat apps. The page keeps scrolling up and down
 * (the element needs `touch-action: pan-y`): only a finger that sets off
 * sideways, to the left, moves the message. Past the mark the phone gives a
 * short buzz, and letting go there answers; the message slides back either
 * way. The element gets the CSS variable `--swipe` (0 to 1, how near the
 * mark it is) for the arrow that shows behind it; the arrow carries
 * `data-stay` and does not move.
 */
export function useSwipeReply(onReply: (() => void) | undefined) {
  const start = useRef<{ x: number; y: number; id: number } | null>(null);
  const dragging = useRef(false);
  const armed = useRef(false);
  const moved = useRef(false);

  // What moves is what the element holds, all but the arrow behind it
  // (marked `data-stay`), which stays where it is and shows.
  const paint = (el: HTMLElement, dx: number, settle: boolean) => {
    for (const child of el.children) {
      if (!(child instanceof HTMLElement) || child.dataset.stay !== undefined) continue;
      child.style.transition = settle ? 'transform 0.22s cubic-bezier(0.2, 0.8, 0.2, 1)' : 'none';
      child.style.transform = dx === 0 ? '' : `translateX(${dx}px)`;
    }
    el.style.setProperty('--swipe', String(Math.min(-dx / SWIPE_REPLY_PX, 1)));
  };
  const end = (el: HTMLElement, answer: boolean) => {
    const was = dragging.current;
    start.current = null;
    dragging.current = false;
    armed.current = false;
    if (!was) return;
    paint(el, 0, true);
    if (answer) onReply?.();
  };

  if (!onReply) return {};
  return {
    onPointerDown: (e: PointerEvent) => {
      // A finger or a pen: with a mouse a drag means choosing text.
      if (e.pointerType === 'mouse') return;
      start.current = { x: e.clientX, y: e.clientY, id: e.pointerId };
      dragging.current = false;
      armed.current = false;
      moved.current = false;
    },
    onPointerMove: (e: PointerEvent) => {
      const from = start.current;
      if (!from || from.id !== e.pointerId) return;
      const el = e.currentTarget as HTMLElement;
      const dx = e.clientX - from.x;
      const dy = e.clientY - from.y;
      if (!dragging.current) {
        if (Math.hypot(dx, dy) < SLACK_PX) return;
        // Up, down or to the right: not ours, the page scrolls.
        if (dx > -SLACK_PX || Math.abs(dy) > Math.abs(dx)) {
          start.current = null;
          return;
        }
        dragging.current = true;
        moved.current = true;
        try {
          el.setPointerCapture(e.pointerId);
        } catch {
          // Gone already: the moves that still come are followed anyway.
        }
      }
      const pull = Math.max(-dx, 0);
      // Up to the mark it follows the finger; past it, it resists.
      const shown = pull <= SWIPE_REPLY_PX ? pull : SWIPE_REPLY_PX + (pull - SWIPE_REPLY_PX) * 0.3;
      paint(el, -Math.min(shown, SWIPE_MOST_PX), false);
      const nowArmed = pull >= SWIPE_REPLY_PX;
      if (nowArmed && !armed.current) navigator.vibrate?.(12);
      armed.current = nowArmed;
    },
    onPointerUp: (e: PointerEvent) => end(e.currentTarget as HTMLElement, armed.current),
    onPointerCancel: (e: PointerEvent) => end(e.currentTarget as HTMLElement, false),
    // The tap that ends a drag must not also open a picture or a file.
    onClickCapture: (e: Event) => {
      if (!moved.current) return;
      moved.current = false;
      e.preventDefault();
      e.stopPropagation();
    },
  };
}

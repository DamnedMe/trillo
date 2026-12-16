// The icons of the design canvas: 24 by 24, drawn with the text's colour.

import type { ComponentChildren } from 'preact';

const PHONE =
  'M22 16.9v3a2 2 0 0 1-2.2 2 19.8 19.8 0 0 1-8.6-3.1 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.1 4.2 2 2 0 0 1 4.1 2h3a2 2 0 0 1 2 1.7c.1.9.4 1.8.7 2.7a2 2 0 0 1-.5 2.1L8 9.8a16 16 0 0 0 6 6l1.3-1.3a2 2 0 0 1 2.1-.4c.9.3 1.8.6 2.7.7a2 2 0 0 1 1.7 2z';

const SHAPES = {
  chat: <path d="M21 12a8 8 0 0 1-11.6 7.1L4 20l1-4.6A8 8 0 1 1 21 12z" />,
  call: <path d={PHONE} />,
  calendar: (
    <>
      <rect x="3" y="4" width="18" height="18" rx="3" />
      <path d="M16 2v4M8 2v4M3 10h18" />
    </>
  ),
  bell: (
    <>
      <path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9" />
      <path d="M10.3 21a1.94 1.94 0 0 0 3.4 0" />
    </>
  ),
  search: (
    <>
      <circle cx="11" cy="11" r="7" />
      <path d="m20 20-3.5-3.5" />
    </>
  ),
  pencil: (
    <>
      <path d="M12 20h9" />
      <path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z" />
    </>
  ),
  close: <path d="M6 6l12 12M18 6 6 18" />,
  back: <path d="m15 18-6-6 6-6" />,
  next: <path d="m9 18 6-6-6-6" />,
  send: <path d="M22 2 11 13M22 2l-7 20-4-9-9-4z" />,
  check: <path d="m5 12.5 4.5 4.5L19 7.5" />,
  sun: (
    <>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />
    </>
  ),
  moon: <path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z" />,
  computer: (
    <>
      <rect x="2" y="4" width="20" height="13" rx="2.5" />
      <path d="M8 21h8M12 17v4" />
    </>
  ),
  phone: (
    <>
      <rect x="6" y="2" width="12" height="20" rx="3" />
      <path d="M11 18h2" />
    </>
  ),
  shield: (
    <>
      <path d="M12 3 5 6v5c0 4.5 3 8.3 7 10 4-1.7 7-5.5 7-10V6z" />
      <path d="m9 12 2 2 4-4" />
    </>
  ),
  people: (
    <>
      <circle cx="9" cy="8" r="3.5" />
      <path d="M2.5 20a6.5 6.5 0 0 1 13 0" />
      <path d="M16 4.7a3.5 3.5 0 0 1 0 6.6M18.5 14.3A6.5 6.5 0 0 1 21.5 20" />
    </>
  ),
  forward: (
    <>
      <path d="m15 17 5-5-5-5" />
      <path d="M4 18v-2a4 4 0 0 1 4-4h12" />
    </>
  ),
  retry: (
    <>
      <path d="M20 11a8 8 0 1 0-2.3 6" />
      <path d="M20 4v7h-7" />
    </>
  ),
  minus: <path d="M5 12h14" />,
  plus: <path d="M12 5v14M5 12h14" />,
  open: <path d="M7 17 17 7M9 7h8v8" />,
  hangup: <path d={PHONE} transform="rotate(135 12 12)" />,
  video: (
    <>
      <rect x="2" y="6" width="14" height="12" rx="3" />
      <path d="m22 8-6 4 6 4z" />
    </>
  ),
  video_off: (
    <>
      <path d="M16 16.5A3 3 0 0 1 13 18H5a3 3 0 0 1-3-3V9a3 3 0 0 1 2-2.8" />
      <path d="M9.5 6H13a3 3 0 0 1 3 3v3l6-4v8l-2.6-1.7" />
      <path d="M3 3l18 18" />
    </>
  ),
  mic_off: (
    <>
      <path d="M9 9v2a3 3 0 0 0 5 2.2" />
      <path d="M15 9.5V5a3 3 0 0 0-5.7-1.3" />
      <path d="M5 10a7 7 0 0 0 11.3 5.5M19 10a7 7 0 0 1-.6 2.8M12 17v5" />
      <path d="M3 3l18 18" />
    </>
  ),
  flip: (
    <>
      <path d="M4 9a8 8 0 0 1 14.5-3.5L20 7" />
      <path d="M20 3v4h-4" />
      <path d="M20 15a8 8 0 0 1-14.5 3.5L4 17" />
      <path d="M4 21v-4h4" />
    </>
  ),
  down: <path d="m6 9 6 6 6-6" />,
  lock: (
    <>
      <rect x="4" y="11" width="16" height="10" rx="2.5" />
      <path d="M8 11V7a4 4 0 0 1 8 0v4" />
    </>
  ),
  incoming: (
    <>
      <path d="M17 7 7 17" />
      <path d="M7 8v9h9" />
    </>
  ),
  missed: (
    <>
      <path d="m4 7 6 6 4-4 6 6" />
      <path d="M4 7v5M4 7h5" />
    </>
  ),
  outgoing: (
    <>
      <path d="M7 17 17 7" />
      <path d="M8 7h9v9" />
    </>
  ),
  sound: (
    <>
      <path d="M11 5 6 9H3v6h3l5 4z" />
      <path d="M15.5 8.5a5 5 0 0 1 0 7M18.5 5.5a9 9 0 0 1 0 13" />
    </>
  ),
  mic: (
    <>
      <rect x="9" y="2" width="6" height="12" rx="3" />
      <path d="M5 10a7 7 0 0 0 14 0M12 17v5" />
    </>
  ),
  file: (
    <>
      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
      <path d="M14 2v6h6" />
    </>
  ),
  picture: (
    <>
      <rect x="3" y="4" width="18" height="16" rx="3" />
      <circle cx="9" cy="10" r="1.8" />
      <path d="m4 18 5.5-5 3.5 3 3-2.5 4 4" />
    </>
  ),
  camera: (
    <>
      <path d="M4 8a2 2 0 0 1 2-2h2l1.5-2h5L16 6h2a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z" />
      <circle cx="12" cy="12.5" r="3.5" />
    </>
  ),
  download: <path d="M12 4v11M7 11l5 5 5-5M5 20h14" />,
  reply: (
    <>
      <path d="m9 17-5-5 5-5" />
      <path d="M20 18v-2a4 4 0 0 0-4-4H4" />
    </>
  ),
  copy: (
    <>
      <rect x="9" y="9" width="12" height="12" rx="2.5" />
      <path d="M5 15V5a2 2 0 0 1 2-2h8" />
    </>
  ),
  paste: (
    <>
      <rect x="8" y="3" width="8" height="4" rx="1" />
      <path d="M16 5h2a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h2" />
    </>
  ),
  trash: (
    <>
      <path d="M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12" />
      <path d="M9 7V4h6v3" />
    </>
  ),
  poll: <path d="M5 20V10M12 20V4M19 20v-7" />,
  archive: (
    <>
      <rect x="3" y="4" width="18" height="5" rx="1.5" />
      <path d="M5 9v9a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V9M10 13h4" />
    </>
  ),
  leave: <path d="M15 4h4a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1h-4M10 16l-4-4 4-4M6 12h10" />,
  pin: (
    <>
      <path d="M12 17v5" />
      <path d="M8 3h8l-1 6 3 4H6l3-4z" />
    </>
  ),
  mute: (
    <>
      <path d="M8.6 3.4A6 6 0 0 1 18 8c0 3 .6 5.1 1.3 6.5M6.3 6.3A6 6 0 0 0 6 8c0 7-3 9-3 9h14" />
      <path d="M10.3 21a1.94 1.94 0 0 0 3.4 0M3 3l18 18" />
    </>
  ),
  eye: (
    <>
      <path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z" />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
  share: <path d="M12 15V3M8 7l4-4 4 4M6 11H5a1 1 0 0 0-1 1v8a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-8a1 1 0 0 0-1-1h-1" />,
  add_box: (
    <>
      <rect x="4" y="4" width="16" height="16" rx="4" />
      <path d="M12 8v8M8 12h8" />
    </>
  ),
} satisfies Record<string, ComponentChildren>;

export type IconName = keyof typeof SHAPES;

export function Icon({ name, size = 22, stroke = 2 }: { name: IconName; size?: number; stroke?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width={stroke}
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      {SHAPES[name]}
    </svg>
  );
}

const BUBBLE = 'M64 30c-21 0-36 13-36 30 0 9 4 16 11 22l-4 14 15-8c4 1 9 2 14 2 21 0 36-13 36-30S85 30 64 30Z';

/** Trillo's speech bubble, without the name. */
export function Logo({ size = 32, loading = false }: { size?: number; loading?: boolean }) {
  return (
    <svg
      class={loading ? 'logo loading' : 'logo'}
      width={size}
      height={size}
      viewBox="14 14 100 100"
      role="img"
      aria-label="Trillo"
    >
      <g class="jump echoes">
        <g class="echo one">
          <path d={BUBBLE} fill="#DB2777" opacity=".9" transform="translate(-8 6)" />
        </g>
        <g class="echo two">
          <path d={BUBBLE} fill="#F9A8D4" opacity=".55" transform="translate(8 -5)" />
        </g>
      </g>
      <g class="jump">
        <g class="body">
          <path class="ink" d={BUBBLE} />
          <circle class="dot" cx="50" cy="60" r="5.5" />
          <circle class="dot" cx="64" cy="60" r="5.5" />
          <circle class="dot" cx="78" cy="60" r="5.5" />
        </g>
      </g>
    </svg>
  );
}

/** One tick: sent. Two: read. */
export function Ticks({ read }: { read: boolean }) {
  return (
    <svg
      width={read ? 17 : 12}
      height="11"
      viewBox={read ? '0 0 17 11' : '0 0 12 11'}
      fill="none"
      stroke="currentColor"
      stroke-width="1.8"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <path d="M1.5 6l3 3 6-7" />
      {read && <path d="M8.5 8.5l.5.5 6-7" />}
    </svg>
  );
}

/** The two solid shapes of a player. */
export function PlayIcon({ playing, size = 15 }: { playing: boolean; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      {playing ? (
        <>
          <rect x="6" y="5" width="4" height="14" rx="1" />
          <rect x="14" y="5" width="4" height="14" rx="1" />
        </>
      ) : (
        <path d="M7 4.5v15a1 1 0 0 0 1.5.9l12-7.5a1 1 0 0 0 0-1.8l-12-7.5A1 1 0 0 0 7 4.5z" />
      )}
    </svg>
  );
}

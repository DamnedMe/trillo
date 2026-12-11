// The round with a person's or a chat's initials, in the colour that the
// desktop app gives to the same id.

import type { Presence } from '../engine/protocol';
import { hue, initials, presenceDot } from '../format';

export function Avatar({
  id,
  name,
  size,
  presence,
}: {
  /** What the colour is taken from: the person's id, or the chat's for a group. */
  id: string;
  name: string;
  size: 'tiny' | 'small' | 'bar' | 'row' | 'big';
  /** With it, the dot of who can be reached. */
  presence?: Presence;
}) {
  const dot = presence ? presenceDot(presence) : null;
  return (
    <span class={`avatar avatar-${size} hue-${hue(id)}`} aria-hidden="true">
      {initials(name)}
      {dot && <span class={`presence presence-${dot}`} />}
    </span>
  );
}

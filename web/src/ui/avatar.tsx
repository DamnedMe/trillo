// The round with a person's or a chat's initials, in the colour that the
// desktop app gives to the same id; the person's photo when they set one.

import { useEffect, useState } from 'preact/hooks';

import type { Presence } from '../engine/protocol';
import { hue, initials, presenceDot } from '../format';

/** Where the rounds find the photos: set once by the session. */
interface PhotoSource {
  /** The `avatar` of a person, by their id; `null` for none (or a chat's id). */
  avatarOf: (id: string) => string | null;
  /** An address of this page for the photo. */
  url: (avatar: string) => Promise<string>;
}

let source: PhotoSource | null = null;
/** Addresses already had, so a round drawn again shows its photo at once. */
const ready = new Map<string, string>();

export function photoSource(next: PhotoSource): void {
  source = next;
}

/** The address of a person's photo, once it is here; `null` meanwhile or without one. */
function usePhoto(id: string): string | null {
  const avatar = source?.avatarOf(id) ?? null;
  const [url, setUrl] = useState<string | null>(avatar ? (ready.get(avatar) ?? null) : null);
  useEffect(() => {
    if (!avatar || !source) {
      setUrl(null);
      return;
    }
    const known = ready.get(avatar);
    if (known) {
      setUrl(known);
      return;
    }
    let live = true;
    source.url(avatar).then(
      (address) => {
        ready.set(avatar, address);
        if (live) setUrl(address);
      },
      // The initials stay; the next time the round is drawn it tries again.
      () => live && setUrl(null),
    );
    return () => {
      live = false;
    };
  }, [avatar]);
  return avatar ? url : null;
}

export function Avatar({
  id,
  name,
  size,
  presence,
}: {
  /** What the colour (and the photo) is taken from: the person's id, or the chat's for a group. */
  id: string;
  name: string;
  size: 'tiny' | 'small' | 'bar' | 'row' | 'big' | 'profile';
  /** With it, the dot of who can be reached. */
  presence?: Presence;
}) {
  const dot = presence ? presenceDot(presence) : null;
  const photo = usePhoto(id);
  return (
    <span class={`avatar avatar-${size} hue-${hue(id)}${photo ? ' has-photo' : ''}`} aria-hidden="true">
      {photo ? <img class="avatar-photo" src={photo} alt="" draggable={false} /> : initials(name)}
      {dot && <span class={`presence presence-${dot}`} />}
    </span>
  );
}

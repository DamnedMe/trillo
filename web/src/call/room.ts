// A call in the browser, through LiveKit: the same rooms, tokens and frame
// encryption as the desktop app (ADR 002), so a phone and a computer hear
// each other.
//
// This file brings the calls library with it, so nothing imports it at
// the top: the session fetches it when a call starts.

import {
  ConnectionError,
  ConnectionErrorReason,
  ConnectionState,
  DisconnectReason,
  type LocalVideoTrack,
  MediaDeviceFailure,
  type Participant,
  Room,
  RoomEvent,
  Track,
  VideoPresets,
  isE2EESupported,
} from 'livekit-client';
import E2eeWorker from 'livekit-client/e2ee-worker?worker';

import { ChatKeyProvider, keyBytes } from './keys';
import type { Facing, LiveCall, Person, Picture, Source, Ticket } from './types';

/** Why a call could not be entered, in words for the person. */
export class CallError extends Error {}

/** Whether this browser can encrypt a call's frames at all. */
export function canCall(): boolean {
  return typeof RTCPeerConnection === 'function' && isE2EESupported();
}

const SOURCES: Record<Source, Track.Source> = {
  camera: Track.Source.Camera,
  screen: Track.Source.ScreenShare,
};

function deviceWords(error: unknown, what: 'microfono' | 'fotocamera'): string {
  const article = what === 'microfono' ? 'il' : 'la';
  switch (MediaDeviceFailure.getFailure(error)) {
    case MediaDeviceFailure.PermissionDenied:
      return `Il browser non mi lascia usare ${article} ${what}: dai il permesso a questa pagina e riprova.`;
    case MediaDeviceFailure.NotFound:
      return what === 'microfono' ? 'Non trovo un microfono.' : 'Non trovo una fotocamera.';
    case MediaDeviceFailure.DeviceInUse:
      return what === 'microfono'
        ? "Il microfono è occupato da un'altra app."
        : "La fotocamera è occupata da un'altra app.";
    default:
      return what === 'microfono' ? 'Non riesco ad aprire il microfono.' : 'Non riesco ad aprire la fotocamera.';
  }
}

const UNREACHABLE = 'Non riesco a raggiungere il server delle chiamate. Controlla la connessione e riprova.';

/**
 * How long entering may take. The calls library gives up by itself on a
 * server that does not answer, but tries again without end one that
 * answers and is not a media server (a wrong address, a project that is
 * gone): the person would look at "Entro nella chiamata…" forever, and the
 * phone would go on knocking after they left the screen.
 */
const ENTER_WITHIN = 40_000;

function enterWords(error: unknown): string {
  if (error instanceof ConnectionError) {
    switch (error.reason) {
      case ConnectionErrorReason.NotAllowed:
        return 'Il server delle chiamate non ha accettato il permesso: riprova tra poco.';
      case ConnectionErrorReason.Cancelled:
        return 'Chiamata annullata.';
      default:
        return UNREACHABLE;
    }
  }
  return 'Non riesco a entrare nella chiamata.';
}

function endWords(reason: DisconnectReason | undefined): string | null {
  switch (reason) {
    case DisconnectReason.CLIENT_INITIATED:
      return null;
    case DisconnectReason.DUPLICATE_IDENTITY:
      return 'Questo telefono è entrato nella chiamata da un\'altra scheda.';
    case DisconnectReason.ROOM_DELETED:
    case DisconnectReason.PARTICIPANT_REMOVED:
      return 'La chiamata è stata chiusa.';
    default:
      return 'La chiamata è caduta.';
  }
}

/**
 * Enters the call. `change` gets the picture of the call, again each time
 * something in it changes. The promise settles once this device is in (or
 * fails with a `CallError`).
 */
export async function enter(
  ticket: Ticket,
  video: boolean,
  change: (picture: Picture) => void,
  traffic: (bytes: number, seconds: number) => void = () => {},
): Promise<LiveCall> {
  if (!canCall()) {
    // Without frame encryption the others would hear noise, and what
    // leaves this phone would not be private: better not to enter.
    throw new CallError('Questo browser non sa cifrare le chiamate: aggiornalo, oppure chiama dal computer.');
  }

  const keys = new ChatKeyProvider();
  const room = new Room({
    adaptiveStream: true,
    dynacast: true,
    encryption: { keyProvider: keys, worker: new E2eeWorker() },
    audioCaptureDefaults: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    videoCaptureDefaults: { facingMode: 'user', resolution: VideoPresets.h720.resolution },
    disconnectOnPageLeave: true,
  });

  let facing: Facing = 'user';
  let since = Date.now();
  let problem: string | null = null;
  let entered = false;
  let ended = false;
  /** Who sent something this phone could not decrypt. */
  const unreadable = new Set<string>();
  /** The others' voices play through these. */
  const voices = new Map<string, HTMLMediaElement>();
  let lock: WakeLockSentinel | null = null;

  const person = (p: Participant, me: boolean): Person => {
    const camera = p.getTrackPublication(Track.Source.Camera);
    const screen = p.getTrackPublication(Track.Source.ScreenShare);
    const live = (pub: typeof camera) => (pub && pub.track && !pub.isMuted ? (pub.trackSid ?? pub.track.sid ?? 'x') : null);
    return {
      id: p.identity,
      // The server names a device "person:device".
      user: p.identity.split(':')[0] ?? p.identity,
      name: p.name || 'Collega',
      me,
      speaking: p.isSpeaking,
      mic: p.isMicrophoneEnabled,
      camera: live(camera),
      screen: live(screen),
    };
  };

  const picture = (): Picture => {
    const me = room.localParticipant;
    const others = [...room.remoteParticipants.values()];
    return {
      state: ended ? 'ended' : room.state === ConnectionState.Connected ? 'live' : 'reconnecting',
      people: [...others.map((p) => person(p, false)), person(me, true)],
      mic: me.isMicrophoneEnabled,
      camera: me.isCameraEnabled,
      facing,
      since,
      encrypted:
        room.isE2EEEnabled &&
        unreadable.size === 0 &&
        others.every((p) => p.trackPublications.size === 0 || p.isEncrypted),
      silent: !room.canPlaybackAudio,
      problem,
    };
  };
  const redraw = () => {
    if (entered) change(picture());
  };
  const say = (words: string) => {
    problem = words;
    redraw();
  };

  const keepAwake = async () => {
    try {
      if (!ended && document.visibilityState === 'visible') lock = (await navigator.wakeLock?.request('screen')) ?? null;
    } catch {
      // The phone may refuse (battery saver): the call goes on, the screen dims.
    }
  };
  const onVisible = () => void keepAwake();

  // What the call server sent this phone, which LiveKit Cloud bills as
  // data transfer: told every half minute and on leaving (see `meter`).
  const meter = new Meter(room);
  // One count at a time, or two could tell the same bytes.
  let counting: Promise<void> = Promise.resolve();
  const report = () =>
    (counting = counting.then(async () => {
      const counted = await meter.take().catch(() => null);
      if (counted) traffic(counted.bytes, counted.seconds);
    }));
  let reporting: ReturnType<typeof setInterval> | null = null;

  const tidy = () => {
    ended = true;
    if (reporting !== null) clearInterval(reporting);
    reporting = null;
    for (const element of voices.values()) element.remove();
    voices.clear();
    document.removeEventListener('visibilitychange', onVisible);
    void lock?.release().catch(() => {});
    lock = null;
  };

  room
    .on(RoomEvent.TrackSubscribed, (track, publication) => {
      if (track.kind === Track.Kind.Audio) {
        const element = track.attach();
        element.hidden = true;
        document.body.append(element);
        voices.set(publication.trackSid, element);
      }
      redraw();
    })
    .on(RoomEvent.TrackUnsubscribed, (track, publication) => {
      if (track.kind === Track.Kind.Audio) {
        track.detach();
        voices.get(publication.trackSid)?.remove();
        voices.delete(publication.trackSid);
      }
      redraw();
    })
    .on(RoomEvent.ParticipantConnected, redraw)
    .on(RoomEvent.ParticipantDisconnected, (p) => {
      unreadable.delete(p.identity);
      redraw();
    })
    .on(RoomEvent.TrackMuted, redraw)
    .on(RoomEvent.TrackUnmuted, redraw)
    .on(RoomEvent.TrackPublished, redraw)
    .on(RoomEvent.TrackUnpublished, redraw)
    .on(RoomEvent.LocalTrackPublished, redraw)
    .on(RoomEvent.LocalTrackUnpublished, redraw)
    .on(RoomEvent.ActiveSpeakersChanged, redraw)
    .on(RoomEvent.ParticipantNameChanged, redraw)
    .on(RoomEvent.ParticipantEncryptionStatusChanged, redraw)
    .on(RoomEvent.AudioPlaybackStatusChanged, redraw)
    .on(RoomEvent.Reconnecting, redraw)
    .on(RoomEvent.SignalReconnecting, redraw)
    .on(RoomEvent.Reconnected, redraw)
    .on(RoomEvent.EncryptionError, (_error, participant) => {
      const who = participant?.identity ?? '';
      if (unreadable.has(who)) return;
      unreadable.add(who);
      // The call key follows who is in the chat: somebody added or removed
      // while the call is on leaves the two sides with different keys.
      say(
        participant?.name
          ? `Non riesco a decifrare ${participant.name}: uscite e rientrate tutti e due nella chiamata.`
          : 'Non riesco a decifrare qualcuno: uscite e rientrate nella chiamata.',
      );
    })
    .on(RoomEvent.MediaDevicesError, (error, kind) => {
      say(deviceWords(error, kind === 'videoinput' ? 'fotocamera' : 'microfono'));
    })
    .on(RoomEvent.Disconnected, (reason) => {
      tidy();
      // Before this phone is in, it is the entering that failed: said below.
      if (!entered) return;
      problem = endWords(reason);
      redraw();
    });

  let late = false;
  const giveUp = setTimeout(() => {
    late = true;
    // Stops the library's attempts: `connect` below then fails as cancelled.
    void room.disconnect().catch(() => {});
  }, ENTER_WITHIN);
  try {
    await keys.setKey(keyBytes(ticket.key));
    await room.setE2EEEnabled(true);
    await room.connect(ticket.url, ticket.token);
  } catch (error) {
    tidy();
    await room.disconnect().catch(() => {});
    throw new CallError(late ? UNREACHABLE : enterWords(error));
  } finally {
    clearTimeout(giveUp);
  }
  entered = true;
  since = Date.now();
  meter.start();
  reporting = setInterval(() => void report(), TRAFFIC_EVERY);
  document.addEventListener('visibilitychange', onVisible);
  void keepAwake();
  // The tap that started the call is the one browsers want before sound.
  void room.startAudio().catch(() => {});

  const call: LiveCall = {
    async setMic(on) {
      try {
        await room.localParticipant.setMicrophoneEnabled(on);
        if (on) problem = null;
      } catch (error) {
        problem = deviceWords(error, 'microfono');
      }
      redraw();
    },
    async setCamera(on) {
      try {
        await room.localParticipant.setCameraEnabled(on, { facingMode: facing });
        if (on) problem = null;
      } catch (error) {
        problem = deviceWords(error, 'fotocamera');
      }
      redraw();
    },
    async flip() {
      const track = room.localParticipant.getTrackPublication(Track.Source.Camera)?.videoTrack as
        | LocalVideoTrack
        | undefined;
      if (!track) return;
      const next: Facing = facing === 'user' ? 'environment' : 'user';
      try {
        await track.restartTrack({ facingMode: next });
        facing = next;
      } catch (error) {
        problem = deviceWords(error, 'fotocamera');
      }
      redraw();
    },
    async unmute() {
      await room.startAudio().catch(() => {});
      redraw();
    },
    show(id, source, element) {
      const p = id === room.localParticipant.identity ? room.localParticipant : room.remoteParticipants.get(id);
      const track = p?.getTrackPublication(SOURCES[source])?.track;
      if (!track) return () => {};
      track.attach(element);
      return () => {
        track.detach(element);
      };
    },
    async leave() {
      await report().catch(() => {});
      await room.disconnect();
    },
  };

  // In. The microphone opens next, then the camera if it is a video call:
  // the browser may ask the person first, and the call is theirs to leave
  // meanwhile.
  redraw();
  void (async () => {
    await call.setMic(true);
    if (video && !ended) await call.setCamera(true);
  })();
  return call;
}

/** How often what was received is told, in milliseconds. */
const TRAFFIC_EVERY = 30_000;

/**
 * Counts the bytes this phone received on its connections to the call
 * server. A connection replaced by a reconnection starts again from zero:
 * a smaller number is then taken as all new.
 */
class Meter {
  private last = new Map<string, number>();
  private since = 0;

  constructor(private readonly room: Room) {}

  start(): void {
    this.since = Date.now();
  }

  /** What came since the last call, or null when there is nothing to tell. */
  async take(): Promise<{ bytes: number; seconds: number } | null> {
    const pcs = this.room.engine?.pcManager;
    const sides = { publisher: pcs?.publisher, subscriber: pcs?.subscriber };
    let bytes = 0;
    for (const [side, pc] of Object.entries(sides)) {
      const report = await pc?.getStats()?.catch(() => undefined);
      if (!report) continue;
      const now = received(report);
      const before = this.last.get(side) ?? 0;
      bytes += now >= before ? now - before : now;
      this.last.set(side, now);
    }
    const seconds = Math.floor((Date.now() - this.since) / 1000);
    // Whole seconds only: the rest counts next time.
    this.since += seconds * 1000;
    return bytes > 0 || seconds > 0 ? { bytes, seconds } : null;
  }
}

/** Bytes received on one connection: its transport, or (Firefox, which has no transport stats) its chosen candidate pair. */
function received(report: RTCStatsReport): number {
  let transport = 0;
  let pairs = 0;
  let hasTransport = false;
  report.forEach((stat: { type: string; bytesReceived?: number; nominated?: boolean; selected?: boolean }) => {
    if (stat.type === 'transport') {
      hasTransport = true;
      transport += stat.bytesReceived ?? 0;
    } else if (stat.type === 'candidate-pair' && (stat.nominated || stat.selected)) {
      pairs += stat.bytesReceived ?? 0;
    }
  });
  return hasTransport ? transport : pairs;
}

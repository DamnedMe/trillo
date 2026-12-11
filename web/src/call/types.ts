// A call as the screens see it. Nothing here pulls in the calls library,
// which is large: it is fetched when a call starts (see `room.ts`).

/** What the engine hands over to enter the call of a chat. */
export interface Ticket {
  /** The media server. */
  url: string;
  /** Lets this device into the chat's room, for a few hours. */
  token: string;
  /** The key only the chat's members can derive, as 64 hex digits. */
  key: string;
}

/** One device in the call (a person with a phone and a computer is two). */
export interface Person {
  /** Unique in the call. */
  id: string;
  /** Trillo's id of the person, for the name and the colours. */
  user: string;
  name: string;
  me: boolean;
  speaking: boolean;
  /** Whether the microphone is open. */
  mic: boolean;
  /** The picture of the camera, when one is arriving; it changes when the track does. */
  camera: string | null;
  /** The same for a shared screen. */
  screen: string | null;
}

export type Facing = 'user' | 'environment';

export interface Picture {
  state: 'live' | 'reconnecting' | 'ended';
  people: Person[];
  /** My own microphone and camera. */
  mic: boolean;
  camera: boolean;
  facing: Facing;
  /** When this device entered, in milliseconds. */
  since: number;
  /** Whether everything that arrives and leaves is encrypted end to end. */
  encrypted: boolean;
  /** The browser wants a tap before it plays the others' voices. */
  silent: boolean;
  /** Something the person should know, in words; the last one. */
  problem: string | null;
}

export type Source = 'camera' | 'screen';

/** A call this device is in. */
export interface LiveCall {
  setMic(on: boolean): Promise<void>;
  setCamera(on: boolean): Promise<void>;
  /** Front camera, back camera. */
  flip(): Promise<void>;
  /** After the tap the browser asked for. */
  unmute(): Promise<void>;
  /** Shows a person's camera or screen in a video element; the answer takes it away again. */
  show(person: string, source: Source, element: HTMLVideoElement): () => void;
  leave(): Promise<void>;
}

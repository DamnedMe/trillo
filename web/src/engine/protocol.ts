// What the page and the engine say to each other.
//
// These types mirror `crates/trillo-web/src/engine.rs` and `view.rs`: when
// one side changes, change the other in the same commit.

export type Presence = 'automatic' | 'available' | 'busy' | 'do_not_disturb' | 'away' | 'invisible';
export type ChatKind = 'direct' | 'group' | 'team';

export interface Account {
  server: string;
  user_id: string;
  device_id: string;
}

/** One device of the account; `current` is this browser. */
export interface Device {
  device_id: string;
  name: string;
  created_at: number;
  last_seen?: number;
  current: boolean;
}

export interface User {
  id: string;
  name: string;
  presence: Presence;
  status: string;
  avatar: string | null;
}

export interface Chat {
  id: string;
  kind: ChatKind;
  title: string;
  members: string[];
  last_at: number;
  last_preview: string;
  unread: number;
  trillo: boolean;
  /** When I last sent a trillo here (ms since 1970): the next one waits a minute. */
  my_trillo_at: number | null;
  pinned: boolean;
  muted: boolean;
  active: boolean;
  /** Set aside under «Archiviate». */
  archived: boolean;
  /** Who created it, when known: only they may delete a group for all. */
  owner: string | null;
  /** Deleted for everyone by who created it. */
  gone: boolean;
}

/** Where a file is and how to open it: given back to the engine as it came. */
export interface FileRef {
  blob: string;
  /** Squeezed before encryption: the engine undoes it. */
  deflate?: boolean;
  key: string;
  name: string;
  size: number;
  mime?: string;
}

/** What an event is about and when (milliseconds since 1970). */
export interface EventInfo {
  title: string;
  start_ms: number;
  end_ms: number;
  notes?: string;
  online: boolean;
  reminder_min: number;
}

export type Rsvp = 'yes' | 'maybe' | 'no';

/** The preview of a text's first link, made by who sent it. */
export interface LinkPreview {
  url: string;
  title: string;
  description?: string;
  site?: string;
  /** The page's picture, small, stored encrypted like a file. */
  image?: FileRef;
}

/** A page read by the server for this phone (`image` in base64). */
export interface PagePreview {
  url: string;
  title: string;
  description: string;
  site: string;
  image?: string;
  image_mime?: string;
}

/**
 * A message's own content: `type` says which other fields are there
 * (`crates/trillo-core/src/content.rs`).
 */
export interface Content {
  id: string;
  type: string;
  text?: string;
  reply_to?: string;
  forwarded_from?: string;
  link?: LinkPreview;
  file?: FileRef;
  caption?: string;
  duration_ms?: number;
  waveform?: number[];
  label?: string;
  question?: string;
  options?: string[];
  multiple?: boolean;
  video?: boolean;
  [field: string]: unknown;
}

/** The messages the page can make by itself and hand to `send`. */
export type Body =
  | { type: 'text'; text: string; reply_to?: string; forwarded_from?: string }
  | { type: 'file'; file: FileRef; caption?: string; forwarded_from?: string }
  | { type: 'voice'; file: FileRef; duration_ms: number; waveform?: number[] }
  | { type: 'sticker'; file: FileRef; label?: string }
  | { type: 'poll'; question: string; options: string[]; multiple: boolean }
  | { type: 'vote'; poll: string; choices: number[] }
  | { type: 'reaction'; target: string; emoji: string }
  | { type: 'edit'; target: string; text: string }
  | { type: 'delete'; target: string }
  | { type: 'call_left'; joined_ms: number; left_ms: number; call?: string };

export interface Message {
  chat_id: string;
  seq: number;
  sender: string;
  at: number;
  edited: boolean;
  deleted: boolean;
  content: Content;
  /** One line that stands for it, for the kinds the page cannot show yet. */
  preview: string;
  reactions: { emoji: string; users: string[] }[];
  tally: { counts: number[]; voters: number; mine: number[]; who: string[] } | null;
  event: CalendarEvent | null;
  /** For a message of mine in a list: how many of the others have read it. */
  read_by: number;
}

/** A meeting or event of one chat. */
export interface CalendarEvent {
  chat_id: string;
  id: string;
  creator: string;
  info: EventInfo;
  cancelled: boolean;
  invited: string[];
  answers: { user: string; answer: Rsvp }[];
}

/** How a call went, for me. */
export type CallOutcome = 'unknown' | 'answered' | 'missed' | 'no_answer';

/** A call somebody started in a chat. */
export interface CallRecord {
  chat_id: string;
  /** The id of the message that announced it. */
  id: string;
  sender: string;
  at: number;
  video: boolean;
  /** Who was in it, as their devices told when they left. */
  people: string[];
  /** When the last one left (0: nobody told yet). */
  until: number;
  /** When the latest of those still in it got in (0: nobody is in it). */
  open_since: number;
  duration_ms: number;
  /** Unknown: going on, or from before devices told. */
  outcome: CallOutcome;
}

export type Update =
  | { type: 'users' }
  | { type: 'chats' }
  | { type: 'message'; message: Message }
  | { type: 'changed'; chat_id: string }
  | { type: 'trillo'; chat_id: string; from: string }
  | { type: 'calendar' }
  | { type: 'calls' };

/** Each command with the value its answer carries. */
export interface Commands {
  open: { args: object; value: Account | null };
  register: {
    args: { server: string; team_secret: string; display_name: string; device_name: string };
    value: Account;
  };
  link_begin: { args: { server: string; code: string; device_name: string }; value: { code: string } };
  link_collect: {
    args: object;
    value: { state: 'waiting' } | { state: 'refused' } | { state: 'linked'; account: Account };
  };
  history_state: { args: object; value: { waiting: boolean } };
  history_take: { args: object; value: { state: 'waiting' } | { state: 'done'; chats: number; messages: number } };
  history_skip: { args: object; value: null };
  devices: { args: object; value: Device[] };
  remove_device: { args: { device: string }; value: null };
  account: { args: object; value: Account | null };
  sync: { args: object; value: Update[] };
  refresh_users: { args: object; value: null };
  ensure_team: { args: object; value: boolean };
  users: { args: object; value: User[] };
  chats: { args: object; value: Chat[] };
  messages: { args: { chat: string; before?: number; limit?: number }; value: Message[] };
  open_direct: { args: { user: string }; value: string };
  create_group: { args: { title: string; members: string[] }; value: string };
  send_text: { args: { chat: string; text: string }; value: string };
  send_trillo: { args: { chat: string }; value: string };
  set_presence: { args: { presence: Presence; status?: string }; value: null };
  remove_photo: { args: object; value: null };
  next_event: { args: object; value: CalendarEvent | null };
  mark_read: { args: { chat: string }; value: null };
  send: { args: { chat: string; body: Body }; value: string };
  /** A page read by the server: the browser cannot read other sites. */
  preview: { args: { url: string }; value: PagePreview };
  set_pinned: { args: { chat: string; pinned: boolean }; value: null };
  set_muted: { args: { chat: string; muted: boolean }; value: null };
  set_archived: { args: { chat: string; archived: boolean }; value: null };
  /** A group still going is left; any other chat is emptied and hidden. */
  delete_for_me: { args: { chat: string }; value: null };
  /** Deletes a group I created, for everyone. */
  delete_for_everyone: { args: { chat: string }; value: null };
  /** «Elimina per me» on one message: gone here and on my other devices. */
  hide_message: { args: { chat: string; id: string }; value: null };
  events: { args: { from_ms: number; to_ms: number }; value: CalendarEvent[] };
  plan_event: { args: { chat: string; info: EventInfo }; value: string };
  cancel_event: { args: { chat: string; event: string }; value: null };
  answer_event: { args: { chat: string; event: string; answer: Rsvp }; value: null };
  /** What it takes to enter the call of a chat (see `call/types.ts`). */
  join_call: { args: { chat: string }; value: { url: string; token: string; key: string } };
  /** What this phone received in a call since the last report: added to the month's total. */
  call_traffic: { args: { bytes: number; seconds: number }; value: null };
  /** Tells the chat that a call has started; answers the message's id. */
  announce_call: { args: { chat: string; video: boolean }; value: string };
  calls: { args: { limit?: number }; value: CallRecord[] };
  /** The server's key for notifications (`applicationServerKey`, base64url). */
  push_key: { args: object; value: string };
  /**
   * Where this phone wants its notifications: the browser's subscription.
   * Sent again whenever a chat is silenced or not any more: the engine
   * adds the list of silenced chats, for which the server sends none.
   */
  push_subscribe: { args: { endpoint: string; p256dh: string; auth: string }; value: null };
  push_unsubscribe: { args: object; value: null };
}

export type CommandName = keyof Commands;

/** The commands that travel with bytes of the page; the sending ones answer the message's id. */
export interface Uploads {
  send_file: { chat: string; name: string; mime?: string; caption?: string };
  /** The bytes are 16-bit samples, little endian, one channel, 16 kHz. */
  send_voice: { chat: string };
  /** My profile photo: a small square JPEG the page already cut (answers nothing). */
  set_photo: object;
  /** A text with its link's preview; the bytes are its picture made small, or none. */
  send_linked: {
    chat: string;
    text: string;
    reply_to?: string;
    link: { url: string; title: string; description: string; site: string };
  };
}

export type UploadName = keyof Uploads;

/** The commands that answer with bytes. */
export interface Fetches {
  file: { file: FileRef };
  /** A voice message as a WAV file. */
  voice: { file: FileRef };
  /** A colleague's profile photo, by their `avatar`. */
  photo: { avatar: string };
}

export type FetchName = keyof Fetches;

/** The engine's self-test, see `crates/trillo-web/src/selftest.rs`. */
export interface SelfTest {
  steps: { name: 'archive' | 'counter' | 'mls' | 'files' | 'server'; ok: boolean; ms: number; error?: string }[];
  visits: number | null;
  sqlite: string | null;
}

/** How long the engine took to get ready. */
export interface Started {
  wasmMs: number;
  storageMs: number;
}

/** Why the engine could not start. */
export type StartFailure = 'busy' | 'wasm' | 'storage';

// ---- between the page and the worker ----------------------------------

export type Request =
  | { id: number; kind: 'start' }
  | { id: number; kind: 'selftest'; server?: string }
  | { id: number; kind: 'call'; command: { cmd: CommandName } & object }
  | { id: number; kind: 'upload'; command: { cmd: UploadName } & object; data: ArrayBuffer }
  | { id: number; kind: 'bytes'; command: { cmd: FetchName } & object }
  /** Closes (`false`) or reopens the live connection, see `EngineClient.listenLive`. */
  | { id: number; kind: 'live'; on: boolean };

export type Reply =
  | { id: number; ok: true; value: unknown }
  | { id: number; ok: false; error: string; status?: number; failure?: StartFailure };

export type Notice =
  | { event: 'updates'; updates: Update[] }
  | { event: 'live'; connected: boolean };

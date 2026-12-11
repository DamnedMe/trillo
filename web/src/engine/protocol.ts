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
  pinned: boolean;
  muted: boolean;
  active: boolean;
}

/** A message's own content: `type` says which other fields are there. */
export interface Content {
  id: string;
  type: string;
  text?: string;
  [field: string]: unknown;
}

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
  tally: { counts: number[]; voters: number; mine: number[] } | null;
  event: CalendarEvent | null;
  /** For a message of mine in a list: how many of the others have read it. */
  read_by: number;
}

/** A meeting or event of one chat. */
export interface CalendarEvent {
  chat_id: string;
  id: string;
  creator: string;
  info: { title: string; start_ms: number; end_ms: number; notes?: string; online: boolean; reminder_min: number };
  cancelled: boolean;
  invited: string[];
  answers: { user: string; answer: 'yes' | 'maybe' | 'no' }[];
}

export type Update =
  | { type: 'users' }
  | { type: 'chats' }
  | { type: 'message'; message: Message }
  | { type: 'changed'; chat_id: string }
  | { type: 'trillo'; chat_id: string; from: string }
  | { type: 'calendar' };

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
  next_event: { args: object; value: CalendarEvent | null };
  mark_read: { args: { chat: string }; value: null };
}

export type CommandName = keyof Commands;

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
  | { id: number; kind: 'call'; command: { cmd: CommandName } & object };

export type Reply =
  | { id: number; ok: true; value: unknown }
  | { id: number; ok: false; error: string; status?: number; failure?: StartFailure };

export type Notice =
  | { event: 'updates'; updates: Update[] }
  | { event: 'live'; connected: boolean };

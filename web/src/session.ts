// What the screens show, kept in one place: the account, the colleagues,
// the chats and the conversation that is open. The engine (in its worker)
// owns the truth; this is its picture, read again whenever the engine says
// something changed.

import { EngineError, type EngineClient } from './engine/client';
import type {
  Account,
  Body,
  CalendarEvent,
  Chat,
  Device,
  EventInfo,
  Message,
  Notice,
  Presence,
  Rsvp,
  StartFailure,
  Update,
  User,
} from './engine/protocol';
import { durationLabel, LARGEST_FILE, Media } from './media';

/** How many messages of a conversation are read at a time. */
const PAGE = 60;
/** Where the engine keeps the archive (the pool of `crates/trillo-web`). */
const ARCHIVE_DIR = '.trillo';

/** What a message on its way is made of, kept for another try. */
type Job =
  | { kind: 'text'; text: string; replyTo?: string }
  | { kind: 'file'; file: Blob; name: string }
  | { kind: 'voice'; pcm: ArrayBuffer };

/** A message of mine on its way: shown at once, gone when the server has it. */
export interface Outgoing {
  key: number;
  /** What stands for it on screen meanwhile. */
  text: string;
  failed: boolean;
  job: Job;
}

export interface OpenChat {
  id: string;
  messages: Message[];
  /** Whether older messages may still be in the archive. */
  more: boolean;
  outgoing: Outgoing[];
}

export interface State {
  phase: 'starting' | 'broken' | 'welcome' | 'history' | 'ready';
  broken: { failure?: StartFailure; message: string } | null;
  account: Account | null;
  users: User[];
  chats: Chat[];
  /** Whether the live connection to the server is up. */
  live: boolean;
  open: OpenChat | null;
  nextEvent: CalendarEvent | null;
  /** The days the calendar shows, and their events once read. */
  calendar: { fromMs: number; toMs: number; events: CalendarEvent[] } | null;
  /** The devices of the account, once asked for. */
  devices: Device[] | null;
  /** The last trillo that arrived, to shake its chat once. */
  ring: { chat: string; from: string; n: number } | null;
}

type Part = 'users' | 'chats' | 'event';

/** In words for the person, whatever went wrong. */
export function words(error: unknown): string {
  if (error instanceof EngineError) return error.message;
  return error instanceof Error ? error.message : String(error);
}

export class Session {
  state: State = {
    phase: 'starting',
    broken: null,
    account: null,
    users: [],
    chats: [],
    live: false,
    open: null,
    nextEvent: null,
    calendar: null,
    devices: null,
    ring: null,
  };

  /** Files, pictures and voice messages, decrypted. */
  readonly media: Media;

  private readonly listeners = new Set<() => void>();
  private keys = 0;
  private rings = 0;

  constructor(private readonly engine: EngineClient) {
    this.media = new Media(engine);
    engine.listen(this.onNotice);
    document.addEventListener('visibilitychange', () => {
      // Back in front of the person: what is on screen has now been read.
      if (document.visibilityState === 'visible' && this.state.open) void this.read(this.state.open.id);
    });
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private set(patch: Partial<State>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Changes the open conversation, if it still is `chat`. */
  private setOpen(chat: string, change: (open: OpenChat) => OpenChat): void {
    const open = this.state.open;
    if (open?.id === chat) this.set({ open: change(open) });
  }

  get server(): string {
    return location.origin;
  }

  get me(): User | undefined {
    const id = this.state.account?.user_id;
    return this.state.users.find((user) => user.id === id);
  }

  user(id: string): User | undefined {
    return this.state.users.find((user) => user.id === id);
  }

  // ---- starting ----------------------------------------------------------

  /** Starts the engine and opens the account this browser has, if any. */
  async start(): Promise<void> {
    try {
      await this.engine.start();
      const account = await this.engine.call('open');
      if (!account) {
        this.set({ phase: 'welcome' });
        return;
      }
      // Linked a moment ago and closed before the chats came over.
      if ((await this.engine.call('history_state')).waiting) {
        this.set({ account, phase: 'history' });
        return;
      }
      // What the archive already has is shown at once; the news follows.
      await this.reload('users', 'chats', 'event');
      this.set({ account, phase: 'ready' });
      void this.catchUp();
    } catch (error) {
      const failure = error instanceof EngineError ? error.failure : undefined;
      this.set({ phase: 'broken', broken: { failure, message: words(error) } });
    }
  }

  /** Fetches what happened while this phone was away. */
  private async catchUp(): Promise<void> {
    // Each step may fail without a line to the server: the next visit, or
    // the live connection coming back, tries again.
    for (const step of ['refresh_users', 'ensure_team', 'sync'] as const) {
      try {
        await this.engine.call(step);
      } catch {
        break;
      }
    }
    await this.reload('users', 'chats', 'event');
    if (this.state.open) await this.reloadOpen(this.state.open.id);
  }

  private async enter(account: Account): Promise<void> {
    this.set({ account });
    await this.catchUp();
    this.set({ phase: 'ready' });
  }

  /** Creates a new person of the team on this phone, with the team code. */
  async register(name: string, teamSecret: string, deviceName: string): Promise<void> {
    const account = await this.engine.call('register', {
      server: this.server,
      team_secret: teamSecret,
      display_name: name,
      device_name: deviceName,
    });
    await this.enter(account);
  }

  /** First step of the link with a computer: gives the six digits to compare. */
  async linkBegin(code: string, deviceName: string): Promise<string> {
    const begun = await this.engine.call('link_begin', { server: this.server, code, device_name: deviceName });
    return begun.code;
  }

  /** Asks whether the computer said yes; once it has, the chats come over. */
  async linkCollect(): Promise<'waiting' | 'refused' | 'linked'> {
    const end = await this.engine.call('link_collect');
    if (end.state === 'linked') this.set({ account: end.account, phase: 'history' });
    return end.state;
  }

  /**
   * Asks whether the computer has left the chats so far, and takes them:
   * gives how many came, or nothing while they are not there yet.
   */
  async historyTake(): Promise<{ chats: number; messages: number } | null> {
    const taken = await this.engine.call('history_take');
    return taken.state === 'done' ? { chats: taken.chats, messages: taken.messages } : null;
  }

  /** Opens the app after the chats came over, or without them. */
  async historyEnd(skip: boolean): Promise<void> {
    if (skip) await this.engine.call('history_skip');
    await this.enter(this.state.account!);
  }

  // ---- reading -----------------------------------------------------------

  private async reload(...parts: Part[]): Promise<void> {
    const patch: Partial<State> = {};
    if (parts.includes('users')) patch.users = await this.engine.call('users');
    if (parts.includes('chats')) patch.chats = await this.engine.call('chats');
    if (parts.includes('event')) {
      patch.nextEvent = await this.engine.call('next_event');
      const shown = this.state.calendar;
      if (shown) {
        const events = await this.engine.call('events', { from_ms: shown.fromMs, to_ms: shown.toMs });
        patch.calendar = { ...shown, events };
      }
    }
    this.set(patch);
  }

  private async reloadOpen(chat: string): Promise<void> {
    const shown = this.state.open?.id === chat ? this.state.open.messages.length : 0;
    const limit = Math.max(PAGE, shown + 20);
    const messages = await this.engine.call('messages', { chat, limit });
    this.setOpen(chat, (open) => ({ ...open, messages, more: open.more || messages.length === limit }));
  }

  private readonly onNotice = (notice: Notice): void => {
    if (notice.event === 'live') this.set({ live: notice.connected });
    else void this.absorb(notice.updates);
  };

  private async absorb(updates: Update[]): Promise<void> {
    const parts = new Set<Part>();
    const open = this.state.open?.id;
    let openChanged = false;
    for (const update of updates) {
      switch (update.type) {
        case 'users':
          // Chat titles are made of names.
          parts.add('users').add('chats');
          break;
        case 'chats':
          parts.add('chats');
          break;
        case 'message':
          parts.add('chats');
          openChanged ||= update.message.chat_id === open;
          break;
        case 'changed':
          parts.add('chats');
          openChanged ||= update.chat_id === open;
          break;
        case 'trillo':
          parts.add('chats');
          this.set({ ring: { chat: update.chat_id, from: update.from, n: ++this.rings } });
          // A phone that can, buzzes; browsers allow it only once the
          // person has touched the page.
          if (navigator.userActivation?.hasBeenActive) navigator.vibrate?.([140, 70, 140]);
          break;
        case 'calendar':
          parts.add('event');
          break;
      }
    }
    try {
      if (open && openChanged) {
        await this.reloadOpen(open);
        if (document.visibilityState === 'visible') await this.read(open);
      }
      await this.reload(...parts);
    } catch {
      // The archive could not be read just now: the next update reads it again.
    }
  }

  // ---- one conversation ---------------------------------------------------

  /** Opens a conversation on screen. */
  async openChat(chat: string): Promise<void> {
    if (this.state.open?.id === chat) return;
    this.set({ open: { id: chat, messages: [], more: false, outgoing: [] } });
    const messages = await this.engine.call('messages', { chat, limit: PAGE });
    this.setOpen(chat, (open) => ({ ...open, messages, more: messages.length === PAGE }));
    await this.read(chat);
  }

  closeChat(): void {
    if (this.state.open) this.set({ open: null });
  }

  /** Tells the others that I have read this conversation. */
  private async read(chat: string): Promise<void> {
    try {
      await this.engine.call('mark_read', { chat });
    } catch {
      // Without a line the others learn it later; here it is read anyway.
    }
    await this.reload('chats');
  }

  /** Reads the page of messages before the oldest one shown. */
  async older(): Promise<void> {
    const open = this.state.open;
    const first = open?.messages[0];
    if (!open || !first || !open.more) return;
    const page = await this.engine.call('messages', { chat: open.id, before: first.seq, limit: PAGE });
    this.setOpen(open.id, (now) => ({
      ...now,
      messages: [...page, ...now.messages],
      more: page.length === PAGE,
    }));
  }

  private queue(text: string, job: Job): void {
    const chat = this.state.open?.id;
    if (!chat) return;
    const key = ++this.keys;
    this.setOpen(chat, (open) => ({ ...open, outgoing: [...open.outgoing, { key, text, failed: false, job }] }));
    void this.deliver(chat, key, job);
  }

  /** Sends a text to the open conversation, as an answer to `replyTo` if given. */
  send(text: string, replyTo?: string): void {
    this.queue(text, { kind: 'text', text, replyTo });
  }

  /** Sends a file or a picture to the open conversation. */
  sendFile(file: File): void {
    if (file.size === 0) throw new Error(`«${file.name}» è vuoto.`);
    if (file.size > LARGEST_FILE) throw new Error(`«${file.name}» supera i 50 MB.`);
    this.queue(`📎 ${file.name}`, { kind: 'file', file, name: file.name });
  }

  /** Sends what the microphone heard (16-bit samples, one channel, 16 kHz). */
  sendVoice(pcm: ArrayBuffer): void {
    const ms = (pcm.byteLength / 2 / 16_000) * 1000;
    this.queue(`🎤 Messaggio vocale (${durationLabel(ms)})`, { kind: 'voice', pcm });
  }

  /** Tries again a message that did not leave. */
  async retry(key: number): Promise<void> {
    const open = this.state.open;
    const waiting = open?.outgoing.find((out) => out.key === key);
    if (!open || !waiting) return;
    this.setOpen(open.id, (now) => ({
      ...now,
      outgoing: now.outgoing.map((out) => (out.key === key ? { ...out, failed: false } : out)),
    }));
    await this.deliver(open.id, key, waiting.job);
  }

  /** Gives up a message that did not leave. */
  drop(key: number): void {
    const open = this.state.open;
    if (open) this.setOpen(open.id, (now) => ({ ...now, outgoing: now.outgoing.filter((out) => out.key !== key) }));
  }

  private async deliver(chat: string, key: number, job: Job): Promise<void> {
    try {
      switch (job.kind) {
        case 'text':
          await this.engine.call('send', { chat, body: { type: 'text', text: job.text, reply_to: job.replyTo } });
          break;
        case 'file':
          await this.engine.upload(
            'send_file',
            { chat, name: job.name, mime: job.file.type },
            await job.file.arrayBuffer(),
          );
          break;
        case 'voice':
          await this.engine.upload('send_voice', { chat }, job.pcm);
          break;
      }
    } catch {
      this.setOpen(chat, (open) => ({
        ...open,
        outgoing: open.outgoing.map((out) => (out.key === key ? { ...out, failed: true } : out)),
      }));
      return;
    }
    // The message is read back before its stand-in goes, so nothing blinks.
    await this.reloadOpen(chat);
    this.setOpen(chat, (open) => ({ ...open, outgoing: open.outgoing.filter((out) => out.key !== key) }));
    await this.reload('chats');
  }

  /** Sends to `chat` something that shows at once when it has left. */
  private async post(chat: string, body: Body): Promise<void> {
    await this.engine.call('send', { chat, body });
    if (this.state.open?.id === chat) await this.reloadOpen(chat);
    await this.reload('chats');
  }

  private get openId(): string {
    const chat = this.state.open?.id;
    if (!chat) throw new Error('Nessuna chat aperta.');
    return chat;
  }

  /** Puts my reaction on a message, or takes it back if it is there. */
  react(target: string, emoji: string): Promise<void> {
    return this.post(this.openId, { type: 'reaction', target, emoji });
  }

  /** My whole choice in a poll; none takes the vote back. */
  vote(poll: string, choices: number[]): Promise<void> {
    return this.post(this.openId, { type: 'vote', poll, choices });
  }

  /** New words for a message of mine. */
  edit(target: string, text: string): Promise<void> {
    return this.post(this.openId, { type: 'edit', target, text });
  }

  /** Takes a message of mine back, for everybody. */
  remove(target: string): Promise<void> {
    return this.post(this.openId, { type: 'delete', target });
  }

  poll(question: string, options: string[], multiple: boolean): Promise<void> {
    return this.post(this.openId, { type: 'poll', question, options, multiple });
  }

  /** Sends a copy of a message to another chat, saying who wrote it. */
  async forward(message: Message, to: string): Promise<void> {
    const content = message.content;
    const author = content.forwarded_from ?? this.user(message.sender)?.name ?? 'Qualcuno';
    let body: Body;
    if (content.type === 'text') body = { type: 'text', text: content.text ?? '', forwarded_from: author };
    else if (content.type === 'file' && content.file) {
      body = { type: 'file', file: content.file, caption: content.caption, forwarded_from: author };
    } else if (content.type === 'voice' && content.file) {
      body = {
        type: 'voice',
        file: content.file,
        duration_ms: content.duration_ms ?? 0,
        waveform: content.waveform,
      };
    } else if (content.type === 'sticker' && content.file) {
      body = { type: 'sticker', file: content.file, label: content.label };
    } else throw new Error('Questo messaggio non si può inoltrare.');
    await this.post(to, body);
  }

  // ---- calendar ---------------------------------------------------------------

  /** Reads the events of these days, and keeps them up to date. */
  async showCalendar(fromMs: number, toMs: number): Promise<void> {
    const events = await this.engine.call('events', { from_ms: fromMs, to_ms: toMs });
    this.set({ calendar: { fromMs, toMs, events } });
  }

  private async afterCalendar(chat: string): Promise<void> {
    if (this.state.open?.id === chat) await this.reloadOpen(chat);
    await this.reload('chats', 'event');
  }

  /** Plans a meeting for the members of `chat`. */
  async planEvent(chat: string, info: EventInfo): Promise<void> {
    await this.engine.call('plan_event', { chat, info });
    await this.afterCalendar(chat);
  }

  async answerEvent(chat: string, event: string, answer: Rsvp): Promise<void> {
    await this.engine.call('answer_event', { chat, event, answer });
    await this.afterCalendar(chat);
  }

  /** Calls off a meeting I planned. */
  async cancelEvent(chat: string, event: string): Promise<void> {
    await this.engine.call('cancel_event', { chat, event });
    await this.afterCalendar(chat);
  }

  // ---- the list of chats ----------------------------------------------------------

  async setPinned(chat: string, pinned: boolean): Promise<void> {
    await this.engine.call('set_pinned', { chat, pinned });
    await this.reload('chats');
  }

  async setMuted(chat: string, muted: boolean): Promise<void> {
    await this.engine.call('set_muted', { chat, muted });
    await this.reload('chats');
  }

  /** Marks a chat as read without opening it. */
  async markRead(chat: string): Promise<void> {
    await this.read(chat);
  }

  /** Sends the nudge to the open conversation. */
  async trillo(): Promise<void> {
    const chat = this.state.open?.id;
    if (!chat) return;
    await this.engine.call('send_trillo', { chat });
    await this.reloadOpen(chat);
    await this.reload('chats');
  }

  // ---- starting conversations ----------------------------------------------

  /** The chat with one colleague, created if it is the first time. */
  async direct(user: string): Promise<string> {
    const chat = await this.engine.call('open_direct', { user });
    await this.reload('chats');
    return chat;
  }

  async createGroup(title: string, members: string[]): Promise<string> {
    const chat = await this.engine.call('create_group', { title, members });
    await this.reload('chats');
    return chat;
  }

  // ---- me and my devices -----------------------------------------------------

  async setPresence(presence: Presence, status?: string): Promise<void> {
    await this.engine.call('set_presence', { presence, status });
    await this.reload('users');
  }

  async loadDevices(): Promise<void> {
    this.set({ devices: await this.engine.call('devices') });
  }

  /** Signs another device of mine out for good. */
  async removeDevice(device: string): Promise<void> {
    await this.engine.call('remove_device', { device });
    await this.loadDevices();
  }

  /**
   * Signs this phone out and empties it: the server forgets the device,
   * then the archive in this browser is deleted. The account and its chats
   * stay on the other devices.
   */
  async unlinkThisPhone(): Promise<void> {
    const device = this.state.account?.device_id;
    if (!device) return;
    await this.engine.call('remove_device', { device });
    // The engine holds the archive's files open: it must go first.
    this.engine.stop();
    // The browser lets go of the files a moment after the engine stops.
    for (let attempt = 0; attempt < 10; attempt++) {
      try {
        const root = await navigator.storage.getDirectory();
        await root.removeEntry(ARCHIVE_DIR, { recursive: true });
        break;
      } catch (error) {
        if (error instanceof DOMException && error.name === 'NotFoundError') break;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
    }
    location.replace('/');
  }
}

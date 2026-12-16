// What the screens show, kept in one place: the account, the colleagues,
// the chats and the conversation that is open. The engine (in its worker)
// owns the truth; this is its picture, read again whenever the engine says
// something changed.

import type { LiveCall, Picture, Source } from './call/types';
import { EngineError, type EngineClient } from './engine/client';
import type {
  Account,
  Body,
  CalendarEvent,
  CallRecord,
  Chat,
  Device,
  EventInfo,
  Message,
  Notice,
  PagePreview,
  Presence,
  Rsvp,
  StartFailure,
  Update,
  User,
} from './engine/protocol';
import { smallPicture } from './links';
import { durationLabel, LARGEST_FILE, Media, squarePhoto } from './media';
import { photoSource } from './ui/avatar';
import { Push, setBadge, type PushStatus } from './push';

/** How many messages of a conversation are read at a time. */
const PAGE = 60;
/** Where the engine keeps the archive (the pool of `crates/trillo-web`). */
const ARCHIVE_DIR = '.trillo';

/** What a message on its way is made of, kept for another try. */
/** A link's preview read for a message being written, with its picture made small. */
export interface ReadyPreview {
  page: PagePreview;
  picture: ArrayBuffer | null;
}

type Job =
  | { kind: 'text'; text: string; replyTo?: string; link?: ReadyPreview }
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

/** The call this phone is entering or in. */
export interface CallState {
  chat: string;
  video: boolean;
  /**
   * `opening` until this phone is in; `failed` when it could not enter and
   * `over` when the call ended by itself: both stay on screen, with
   * `message`, until the person closes them.
   */
  phase: 'opening' | 'live' | 'failed' | 'over';
  picture: Picture | null;
  message: string | null;
  /** The call goes on, its screen is put away. */
  small: boolean;
}

/** A call somebody just started, to answer or let go. */
export interface Incoming {
  chat: string;
  /** The message that announced the call. */
  id: string;
  from: string;
  video: boolean;
  n: number;
}

/** A call that just started rings this long. */
const RING_MS = 40_000;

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
  call: CallState | null;
  incoming: Incoming | null;
  /** The calls of my chats, newest first, once asked for. */
  calls: CallRecord[] | null;
  /** Where this phone stands with notifications. */
  push: PushStatus;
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
    call: null,
    incoming: null,
    calls: null,
    push: 'checking',
  };

  /** Files, pictures and voice messages, decrypted. */
  readonly media: Media;
  /** Notifications for when Trillo is closed. */
  readonly push: Push;

  private readonly listeners = new Set<() => void>();
  private keys = 0;
  private rings = 0;
  private live: LiveCall | null = null;
  /** Grows with each call entered or left: what an older one says is dropped. */
  private callRun = 0;
  /** The chat whose call this phone is in, and since when: told when it leaves. */
  /** The call this phone is in; `told` is the call id it told on getting in, kept for leaving. */
  private joined: { chat: string; at: number; call?: string; told?: string } | null = null;
  private ringTimer = 0;

  constructor(private readonly engine: EngineClient) {
    this.media = new Media(engine);
    // The rounds of the people show their photo, wherever they are drawn.
    photoSource({
      avatarOf: (id) => this.state.users.find((user) => user.id === id)?.avatar ?? null,
      url: (avatar) => this.media.photo(avatar),
    });
    this.push = new Push(engine, () => {
      this.set({ push: this.push.status });
      this.rest();
    });
    engine.listen(this.onNotice);
    // Closing the page in a call: the chat is told all the same, if it can be.
    addEventListener('pagehide', () => this.tellLeft());
    document.addEventListener('visibilitychange', () => {
      this.rest();
      // Back in front of the person: what is on screen has now been read.
      if (document.visibilityState === 'visible' && this.state.open) void this.read(this.state.open.id);
    });
  }

  /**
   * Off screen, a phone with notifications lets go of its live connection:
   * that is how the server knows to send them (and a phone in a pocket
   * stops the page anyway). In a call the connection stays, because the
   * call's keys change with the chat's. Back on screen, it reconnects.
   */
  private rest(): void {
    if (this.state.phase !== 'ready') return;
    const away = document.visibilityState === 'hidden' && this.push.status === 'on' && !this.inCall;
    void this.engine.listenLive(!away).catch(() => {});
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
        void this.push.start();
        return;
      }
      // What the archive already has is shown at once; the news follows.
      await this.reload('users', 'chats', 'event');
      this.set({ account, phase: 'ready' });
      void this.push.start();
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
    void this.push.start();
    keepStorage();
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
    if (end.state === 'linked') {
      this.set({ account: end.account, phase: 'history' });
      // By the time the chats have come over, "Tutto pronto" knows
      // whether this phone can be asked about notifications.
      void this.push.start();
    }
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
    if (parts.includes('chats')) {
      patch.chats = await this.engine.call('chats');
      // On Trillo's icon: how many chats wait to be read.
      setBadge(patch.chats.filter((chat) => chat.active && !chat.muted && (chat.unread > 0 || chat.trillo)).length);
    }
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

  /**
   * Trillo open but not on screen, and connected (in a call): the server
   * sends no notification, so the page shows one. Same rules as the
   * server's: nothing on "do not disturb", and from a silenced chat only
   * calls and trilli.
   */
  private tellOffScreen(message: Message): void {
    if (document.visibilityState !== 'hidden' || this.push.status !== 'on') return;
    if (message.sender === this.state.account?.user_id || this.me?.presence === 'do_not_disturb') return;
    const kind = message.content.type;
    const about = kind === 'call' ? 'call' : kind === 'trillo' ? 'trillo' : 'message';
    if (!message.preview || ['vote', 'reaction', 'edit', 'delete'].includes(kind)) return;
    const chat = this.state.chats.find((c) => c.id === message.chat_id);
    if (chat?.muted && about === 'message') return;
    const name = this.user(message.sender)?.name ?? 'Trillo';
    const title = chat && chat.kind !== 'direct' ? `${name} · ${chat.title}` : name;
    void this.push.show(title, message.preview, message.chat_id, about);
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
          if (update.message.content.type === 'call') {
            this.ringFor(update.message);
            void this.loadCalls().catch(() => {});
          }
          this.tellOffScreen(update.message);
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
        case 'calls':
          void this.loadCalls().catch(() => {});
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

  /**
   * Sends a text to the open conversation, as an answer to `replyTo` if
   * given, with the preview of its first link if one was read.
   */
  send(text: string, replyTo?: string, link?: ReadyPreview): void {
    this.queue(text, { kind: 'text', text, replyTo, link });
  }

  /** What a page says about itself, read by the server for this phone. */
  async preview(url: string): Promise<ReadyPreview> {
    const page = await this.engine.call('preview', { url });
    const picture = page.image ? await smallPicture(page.image, page.image_mime ?? '') : null;
    return { page: { ...page, image: undefined }, picture };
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
          if (job.link) {
            const { page, picture } = job.link;
            await this.engine.upload(
              'send_linked',
              {
                chat,
                text: job.text,
                reply_to: job.replyTo,
                link: { url: page.url, title: page.title, description: page.description, site: page.site },
              },
              picture ?? new ArrayBuffer(0),
            );
          } else {
            await this.engine.call('send', { chat, body: { type: 'text', text: job.text, reply_to: job.replyTo } });
          }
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

  /** «Elimina per me»: the message leaves my devices; the others keep it. */
  async hide(target: string): Promise<void> {
    const chat = this.openId;
    await this.engine.call('hide_message', { chat, id: target });
    if (this.state.open?.id === chat) await this.reloadOpen(chat);
    await this.reload('chats');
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
    // The server keeps the list of silenced chats: it sends no
    // notification for their messages.
    void this.push.refresh();
  }

  async setArchived(chat: string, archived: boolean): Promise<void> {
    await this.engine.call('set_archived', { chat, archived });
    await this.reload('chats');
  }

  /** «Elimina per me», or «Esci ed elimina» for a group still going. */
  async deleteForMe(chat: string): Promise<void> {
    await this.engine.call('delete_for_me', { chat });
    await this.reload('chats');
  }

  async deleteForEveryone(chat: string): Promise<void> {
    await this.engine.call('delete_for_everyone', { chat });
    await this.reload('chats');
  }

  // ---- notifications -----------------------------------------------------

  /** From a tap: asks the person and switches notifications on. */
  enablePush(): Promise<void> {
    return this.push.enable();
  }

  disablePush(): Promise<void> {
    return this.push.disable();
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

  // ---- calls ---------------------------------------------------------------

  /** Whether a call is being entered or is on. */
  get inCall(): boolean {
    const phase = this.state.call?.phase;
    return phase === 'opening' || phase === 'live';
  }

  /**
   * Enters the call of a chat. With `announce` it is a new call: once this
   * phone is in, the chat is told and the others' devices ring.
   */
  async enterCall(chat: string, video: boolean, announce: boolean, callId?: string): Promise<void> {
    const now = this.state.call;
    if (now && this.inCall) {
      // One call at a time: the one that is on comes back in front.
      if (now.chat !== chat) throw new Error('Sei già in una chiamata: esci da quella, poi entra in questa.');
      this.set({ call: { ...now, small: false } });
      return;
    }
    const run = ++this.callRun;
    this.stopRinging();
    this.set({ call: { chat, video, phase: 'opening', picture: null, message: null, small: false } });
    try {
      // The calls library is large: it comes only now, with the ticket.
      const [ticket, room] = await Promise.all([this.engine.call('join_call', { chat }), import('./call/room')]);
      if (run !== this.callRun) return;
      const live = await room.enter(
        ticket,
        video,
        (picture) => this.onPicture(run, picture),
        (bytes, seconds) => void this.engine.call('call_traffic', { bytes, seconds }).catch(() => {}),
      );
      if (run !== this.callRun) {
        // The person gave up while this phone was entering.
        void live.leave();
        return;
      }
      this.live = live;
      this.joined = { chat, at: Date.now(), call: callId, told: callId };
      this.tellJoined();
      const call = this.state.call;
      if (call?.phase === 'opening') this.set({ call: { ...call, phase: 'live' } });
      if (announce) void this.announce(chat, video);
    } catch (error) {
      if (run !== this.callRun) return;
      this.live = null;
      this.set({ call: { chat, video, phase: 'failed', picture: null, message: words(error), small: false } });
    }
  }

  private async announce(chat: string, video: boolean): Promise<void> {
    try {
      const id = await this.engine.call('announce_call', { chat, video });
      if (this.joined?.chat === chat) this.joined.call = id;
      await this.reloadOpen(chat);
      await this.reload('chats');
      await this.loadCalls();
    } catch {
      // The call is on all the same: the others can enter from the chat
      // once somebody says so.
    }
  }

  private onPicture(run: number, picture: Picture): void {
    const call = this.state.call;
    if (run !== this.callRun || !call) return;
    if (picture.state !== 'ended') {
      this.set({ call: { ...call, phase: 'live', picture } });
      return;
    }
    // Over: by my own hand it just closes, otherwise it says why first.
    this.live = null;
    this.tellLeft();
    this.callRun++;
    this.set({ call: picture.problem ? { ...call, phase: 'over', picture: null, message: picture.problem } : null });
    this.rest();
  }

  /** Leaves the call, or closes what is left of one on screen. */
  async leaveCall(): Promise<void> {
    const live = this.live;
    this.live = null;
    this.tellLeft();
    this.callRun++;
    this.set({ call: null });
    await live?.leave().catch(() => {});
    this.rest();
  }

  /** Puts the call's screen away, or brings it back. */
  showCall(shown: boolean): void {
    const call = this.state.call;
    if (call && call.small === shown) this.set({ call: { ...call, small: !shown } });
  }

  callMic(on: boolean): void {
    void this.live?.setMic(on);
  }

  callCamera(on: boolean): void {
    void this.live?.setCamera(on);
  }

  callFlip(): void {
    void this.live?.flip();
  }

  /** After the tap a browser wants before it plays the others' voices. */
  callUnmute(): void {
    void this.live?.unmute();
  }

  /** Shows somebody's camera or screen in a video element; the answer takes it away. */
  callShow(person: string, source: Source, element: HTMLVideoElement): () => void {
    return this.live?.show(person, source, element) ?? (() => {});
  }

  /** Tells the chat this phone was in its call, for the call history. */
  /** The chat learns somebody is in its call: it offers to join until the last one leaves. */
  private tellJoined(): void {
    const joined = this.joined;
    if (!joined) return;
    const body = { type: 'call_left' as const, joined_ms: joined.at, left_ms: 0, call: joined.told };
    void this.engine
      .call('send', { chat: joined.chat, body })
      .then(() => this.loadCalls())
      .catch(() => {});
  }

  private tellLeft(): void {
    const joined = this.joined;
    this.joined = null;
    if (!joined) return;
    // The same call id as when getting in, so the two tie up.
    const body = { type: 'call_left' as const, joined_ms: joined.at, left_ms: Date.now(), call: joined.told };
    void this.engine
      .call('send', { chat: joined.chat, body })
      .then(() => this.loadCalls())
      .catch(() => {});
  }

  /** Reads the calls of my chats, for their list and the calendar. */
  async loadCalls(): Promise<void> {
    this.set({ calls: await this.engine.call('calls', { limit: 300 }) });
  }

  /** Sends a trillo to a chat that is not open. */
  async trilloTo(chat: string): Promise<void> {
    await this.engine.call('send_trillo', { chat });
    await this.reload('chats');
  }

  /** A call that just started rings, unless I asked for quiet or am in one. */
  private ringFor(message: Message): void {
    if (message.sender === this.state.account?.user_id || this.inCall) return;
    if (Date.now() - message.at > RING_MS || this.me?.presence === 'do_not_disturb') return;
    this.stopRinging();
    this.set({
      incoming: {
        chat: message.chat_id,
        id: message.content.id,
        from: message.sender,
        video: message.content.video === true,
        n: ++this.rings,
      },
    });
    this.ringTimer = window.setTimeout(() => this.stopRinging(), RING_MS);
    if (navigator.userActivation?.hasBeenActive) navigator.vibrate?.([300, 150, 300, 150, 300]);
  }

  /** Lets a ringing call go. */
  stopRinging(): void {
    clearTimeout(this.ringTimer);
    if (this.state.incoming) this.set({ incoming: null });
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

  /** Sets my profile photo from a picture the person picked. */
  async setPhoto(picked: Blob): Promise<void> {
    await this.engine.upload('set_photo', {}, await squarePhoto(picked));
    await this.reload('users');
  }

  async removePhoto(): Promise<void> {
    await this.engine.call('remove_photo');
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
    await this.push.forget();
    setBadge(0);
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

/**
 * Asks the browser not to wipe Trillo's storage when the phone runs short
 * of space: the keys of a linked phone live there, and losing them means
 * linking again. Chrome and Safari answer without asking the person; the
 * answer is kept, so a browser that would ask asks only once.
 */
function keepStorage(): void {
  const storage = navigator.storage;
  if (!storage?.persist) return;
  try {
    if (localStorage.getItem('trillo-memoria-chiesta')) return;
    localStorage.setItem('trillo-memoria-chiesta', '1');
  } catch {
    return;
  }
  storage.persisted().then((kept) => (kept ? true : storage.persist())).catch(() => {});
}

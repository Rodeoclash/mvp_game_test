import { type Controls, IDLE } from "../game/planning";
import { type PastEvent, weaponNote } from "../game/playback";
import { Session } from "../game/session";
import {
  type Constants,
  type Presentation,
  sessionOptions,
} from "../game/settings";
import type { BotStyle, Sim } from "../sim";
import type {
  Lobby,
  Result,
  RoomChannel,
  RoomRequests,
  Score,
  SliceMessage,
  Started,
  Status,
} from "./channel";

/** The least time between two drafts. */
const DRAFT_INTERVAL_MS = 100;
// Planning ends this much early here, so that the last draft gets to the server
// before planning ends there.
const DEADLINE_MARGIN_MS = 200;
// How often to ask for a sign of life when the next slice is late.
const PROBE_INTERVAL_MS = 2000;

/** A match being played. */
export interface Match {
  readonly session: Session;
  readonly constants: Constants;
  /** By slot. */
  readonly names: readonly string[];
  /** The file of the level. */
  readonly map: Uint8Array;
}

export interface DriverOptions {
  sim: Sim;
  /** Fetches the file of a level. */
  loadMap(path: string): Promise<Uint8Array>;
  presentation: Presentation;
  channel: RoomChannel;
  /** The server said something, or the connection was lost. */
  onChange?(): void;
  /** The server refused to change the bots or the level, for this reason. */
  onLobbyRefused?(reason: string): void;
  /** The level cannot be loaded, so there is no match to follow. */
  onLoadFailed?(error: unknown): void;
  /** Milliseconds on any clock. */
  now(): number;
}

/** When the phases of a slice begin and end, on the clock of the options. */
interface Schedule {
  planningStart: number;
  planningEnd: number;
  matchEnd: number;
}

/**
 * The user's side of a room. Follows what the server says, and sends it the
 * user's plans. The server resolves every slice.
 */
export class RoomDriver {
  /** The room between matches, or `null` before the first word about it. */
  lobby: Lobby | null = null;
  match: Match | null = null;
  /** The outcome of the match that just ended, until the user has seen it. */
  result: Result | null = null;
  /** Whether the server can hear the user. */
  isOnline = false;

  readonly #options: DriverOptions;
  #started: Started | null = null;
  #map: Uint8Array | null = null;
  // What to do about the messages that came while a level is loading.
  #held: (() => void)[] | null = null;
  #slice: SliceMessage | null = null;
  #scoresBefore: readonly Score[] = [];
  #status: Status = { ready: [], connected: [] };
  #schedule: Schedule = { planningStart: 0, planningEnd: 0, matchEnd: 0 };
  // Until when the session has been brought up to date.
  #updatedAt = 0;

  // Whether the user pressed Ready. The server hears it after the last draft.
  #isReady = false;
  // Whether the server has yet to get the latest draft.
  #isDirty = false;
  #sentAt = Number.NEGATIVE_INFINITY;
  // Counts drafts, to tell which one a reply is about.
  #draft = 0;

  constructor(options: DriverOptions) {
    this.#options = options;
    const { channel, now } = options;
    const listen = <T>(handle: (payload: T, at: number) => void) => {
      return (payload: T) => {
        const at = now();
        this.#receive(() => {
          handle.call(this, payload, at);
          options.onChange?.();
        });
      };
    };
    channel.on("lobby", listen(this.#onLobby));
    channel.on("started", listen(this.#onStarted));
    channel.on("slice", listen(this.#onSlice));
    channel.on("status", listen(this.#onStatus));
    channel.on("finished", listen(this.#onFinished));
  }

  /** Whether the user is done, with the match about to start or with the plan. */
  get isReady(): boolean {
    if (this.match) return this.#isReady;
    return this.lobby?.players.find(({ you }) => you)?.ready ?? false;
  }

  /** Whether the server takes plans right now, as far as the user can tell. */
  get isPlanning(): boolean {
    const { planningStart, planningEnd } = this.#schedule;
    const now = this.#options.now();
    return this.match !== null && now >= planningStart && now < planningEnd;
  }

  /** Whether nothing comes after the slice being played. */
  get isLastSlice(): boolean {
    return this.#slice?.planning_ms === 0;
  }

  get planningMsLeft(): number {
    return Math.max(0, this.#schedule.planningEnd - this.#options.now());
  }

  get matchMsLeft(): number {
    return Math.max(0, this.#schedule.matchEnd - this.#options.now());
  }

  /** The hash of the state that the slice being planned starts from. */
  get hash(): string | null {
    return this.#slice?.hash ?? null;
  }

  /** The frags of each player, without giving away what is still to be seen. */
  get scores(): readonly Score[] {
    const isWatching = this.match?.session.phase === "action";
    return isWatching ? this.#scoresBefore : (this.#slice?.scores ?? []);
  }

  isPlayerReady(slot: number): boolean {
    return this.#status.ready.includes(slot);
  }

  isPlayerConnected(slot: number): boolean {
    return this.#status.connected.includes(slot);
  }

  /** How many others the end of planning waits for. */
  get waitingFor(): number {
    const { ready, connected } = this.#status;
    return connected.filter(
      (slot) => slot !== this.#started?.slot && !ready.includes(slot),
    ).length;
  }

  /** Marks the user as ready, or takes it back. */
  toggleReady(): void {
    const { channel } = this.#options;
    if (!this.match) {
      if (this.isOnline) channel.push("ready", { ready: !this.isReady });
      return;
    }
    const { session } = this.match;
    if (!this.#isReady) {
      session.commit();
    } else if (this.planningMsLeft > 0) {
      this.#isReady = false;
      session.isLocked = false;
      if (this.isOnline) channel.push("ready", { ready: false });
    }
  }

  /** Asks for a bot in the lobby. The server says when it is there. */
  addBot(style: BotStyle): void {
    this.#changeLobby("add_bot", { style });
  }

  /** Asks to remove the bot at `index` among the players of the lobby. */
  removeBot(index: number): void {
    this.#changeLobby("remove_bot", { index });
  }

  /** Asks for another level. The server says when the room has it. */
  setMap(map: string): void {
    this.#changeLobby("set_map", { map });
  }

  /** Goes on from the result to the lobby. */
  dismissResult(): void {
    this.result = null;
    this.#options.onChange?.();
  }

  connectionLost(): void {
    this.isOnline = false;
    // The server says it all again.
    this.#held = null;
    // No reply will come to what was sent.
    this.#draft += 1;
    this.#options.onChange?.();
  }

  /** Drops everything, for a user who is no longer in the room. */
  close(): void {
    this.isOnline = false;
    this.lobby = null;
    this.result = null;
    this.#endMatch();
  }

  /**
   * Lets the time since the last call pass, and sends what is due. To be called
   * with every frame, and now and then while there are none, as in a hidden tab.
   * `poll` is called once per planning tick.
   */
  update(poll: () => Controls): void {
    if (!this.match) return;
    const { planningStart, planningEnd } = this.#schedule;
    const now = this.#options.now();
    this.match.session.update((now - this.#updatedAt) / 1000, poll);
    this.#updatedAt = now;
    if (now >= planningEnd) this.match.session.isLocked = true;
    if (!this.isOnline || now < planningStart) return;
    if (now < planningEnd) {
      const isDue = now - this.#sentAt >= DRAFT_INTERVAL_MS;
      if (this.#isDirty && isDue) this.#sendDraft();
    } else if (
      this.#isDirty ||
      // The answer does not matter, unless it is that the room is gone.
      now - Math.max(this.#sentAt, planningEnd) >= PROBE_INTERVAL_MS
    ) {
      this.#sendDraft();
    }
  }

  #changeLobby<R extends "add_bot" | "remove_bot" | "set_map">(
    request: R,
    payload: RoomRequests[R],
  ): void {
    if (!this.isOnline) return;
    const { channel, onLobbyRefused } = this.#options;
    channel.push(request, payload, (refusal) => {
      if (refusal !== null) onLobbyRefused?.(refusal);
    });
  }

  #onLobby(lobby: Lobby): void {
    this.isOnline = true;
    this.lobby = lobby;
    this.#endMatch();
  }

  #onStarted(started: Started): void {
    // Nothing new to a user who comes back.
    if (this.match) return;
    this.result = null;
    this.#started = started;
    this.#load(started);
  }

  /** Holds back everything that the server says until the level is there. */
  async #load({ map_path, config_b64 }: Started): Promise<void> {
    const { sim, loadMap, onLoadFailed } = this.#options;
    const held: (() => void)[] = [];
    this.#held = held;
    try {
      const map = await loadMap(map_path);
      // The user has left since, or lost the connection.
      if (this.#held !== held) return;
      sim.init(Uint8Array.fromBase64(config_b64), map);
      this.#map = map;
    } catch (error) {
      if (this.#held !== held) return;
      this.#held = null;
      onLoadFailed?.(error);
      return;
    }
    this.#held = null;
    // One of them can be the start of the next match, which holds back the rest.
    for (const handle of held) this.#receive(handle);
  }

  #receive(handle: () => void): void {
    if (this.#held) this.#held.push(handle);
    else handle();
  }

  /** `at` is when the message came. */
  #onSlice(slice: SliceMessage, at: number): void {
    const before = this.#slice;
    this.isOnline = true;
    this.#slice = slice;
    this.#follow(slice, at);
    if (slice.index === before?.index && this.match) {
      // Back in the slice that the user left, where the server has forgotten
      // the plan.
      this.match.session.isLocked = this.#isReady;
      this.#isDirty = true;
      return;
    }

    this.#isReady = false;
    this.#isDirty = false;
    this.#draft += 1;
    // The playback starts now, even if the last update was long ago.
    this.#updatedAt = at;
    this.#scoresBefore = before?.scores ?? slice.scores;
    const state = Uint8Array.fromBase64(slice.state_b64);
    if (!this.match) {
      this.match = this.#newMatch(state);
    } else if (
      slice.trace_b64 &&
      slice.playback_ms > 0 &&
      slice.index - 1 === before?.index
    ) {
      const { session, constants } = this.match;
      session.play(Uint8Array.fromBase64(slice.trace_b64), state);
      // Skips what a user who comes back has missed.
      const { playback_speed } = this.#started as Started;
      const playbackSeconds =
        session.ticksPerSlice / constants.tick_rate / playback_speed;
      const missed = playbackSeconds - slice.playback_ms / 1000;
      if (missed > 0) session.update(missed, () => IDLE);
    } else {
      this.match.session.startFrom(state);
    }
    if (this.isLastSlice) this.match.session.isLocked = true;
  }

  #onStatus(status: Status): void {
    this.#status = status;
  }

  #onFinished(result: Result): void {
    this.result = result;
    this.#endMatch();
  }

  #endMatch(): void {
    this.match = null;
    this.#held = null;
    this.#started = null;
    this.#slice = null;
    this.#draft += 1;
  }

  #follow(slice: SliceMessage, at: number): void {
    const { playback_ms, planning_ms, match_ms_left } = slice;
    const planningStart = at + playback_ms;
    this.#schedule = {
      planningStart,
      planningEnd:
        planningStart + Math.max(0, planning_ms - DEADLINE_MARGIN_MS),
      matchEnd: at + match_ms_left,
    };
  }

  #newMatch(state: Uint8Array): Match {
    const { sim, presentation } = this.#options;
    const started = this.#started;
    const map = this.#map;
    if (!started || !map) {
      throw new Error("got a slice before the start of the match");
    }
    const { slot, players, config_b64, playback_speed } = started;
    const constants: Constants = JSON.parse(
      new TextDecoder().decode(Uint8Array.fromBase64(config_b64)),
    );
    const names: string[] = [];
    for (const { slot, name } of players) names[slot] = name;
    const session = new Session(
      sim,
      sessionOptions(constants, { ...presentation, playback_speed }, slot),
      {
        onPlanChange: () => {
          this.#isDirty = true;
        },
        onCommit: () => {
          this.#isReady = true;
          this.#isDirty = true;
          if (this.isOnline && this.isPlanning) this.#sendDraft();
        },
      },
      state,
    );
    return { session, constants, names, map };
  }

  #sendDraft(): void {
    if (!this.match) return;
    const { session } = this.match;
    const { channel, now } = this.#options;
    this.#isDirty = false;
    this.#sentAt = now();
    this.#draft += 1;
    const draft = this.#draft;
    channel.push("plan", { plan: session.plan.toBase64() }, (refusal) => {
      if (draft !== this.#draft) return;
      if (refusal === null) {
        // Only now, as the server ignores it while it is not planning.
        if (this.#isReady) channel.push("ready", { ready: true });
      } else if (refusal === "not_planning") {
        // Too early by the clock of the server, or too late.
        if (this.isPlanning) this.#isDirty = true;
      } else {
        throw new Error(`the server refused the plan: ${refusal}`);
      }
    });
  }
}

/** The hits among `events`, in words, as seen by the player in `slot`. */
export function feedLines(
  events: readonly PastEvent[],
  names: readonly string[],
  slot: number,
): string[] {
  const nameOf = (player: number) =>
    player === slot ? "you" : (names[player] ?? "someone");
  return events.flatMap(({ event }) => {
    if (event.kind !== "hit" && event.kind !== "blast_hit") return [];
    const { owner, victim, killed } = event;
    const self = owner === slot ? "yourself" : "themselves";
    const whom = owner === victim ? self : nameOf(victim);
    const verb = killed ? "killed" : "hit";
    return [`${nameOf(owner)} ${verb} ${whom}${weaponNote(event)}`];
  });
}

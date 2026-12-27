import { type Channel, Socket } from "phoenix";
import type { BotStyle } from "../sim";

// Mirrors server/lib/fps_game/rooms.ex and
// server/lib/fps_game_web/channels/room_json.ex. Change them together.

/** The outcome of a match. Winners share first place. */
export interface Result {
  scores: { slot: number; name: string; frags: number }[];
  winners: number[];
}

export interface LobbyPlayer {
  name: string;
  /** How it plays, if it is a bot. */
  bot: BotStyle | null;
  ready: boolean;
  connected: boolean;
  you: boolean;
}

export interface Lobby {
  players: LobbyPlayer[];
  min_players: number;
  max_players: number;
  /** The name of the level of the next match. */
  map: string;
  /** The names of those to choose from. */
  maps: string[];
  last_result: Result | null;
}

export interface Started {
  /** The user's own. It is the player index in the simulation. */
  slot: number;
  players: { slot: number; name: string; bot: BotStyle | null }[];
  config_b64: string;
  /** Where the file of the level is. */
  map_path: string;
  playback_speed: number;
}

export interface Score {
  slot: number;
  frags: number;
}

/**
 * The world after `index` slices. Planning starts `playback_ms` after this
 * message and lasts `planning_ms`, or is over if that is 0.
 */
export interface SliceMessage {
  index: number;
  state_b64: string;
  trace_b64: string | null;
  hash: string | null;
  scores: Score[];
  playback_ms: number;
  planning_ms: number;
  match_ms_left: number;
}

/** The slots of the players who are ready, and of those who are here. */
export interface Status {
  ready: number[];
  connected: number[];
}

/** What the server sends. */
export interface RoomEvents {
  lobby: Lobby;
  started: Started;
  slice: SliceMessage;
  status: Status;
  finished: Result;
}

/** What the client sends. */
export interface RoomRequests {
  ready: { ready: boolean };
  plan: { plan: string };
  add_bot: { style: BotStyle };
  /** The position among the players of the lobby. */
  remove_bot: { index: number };
  set_map: { map: string };
  leave: Record<string, never>;
}

/** What a match needs from the connection to its room. */
export interface RoomChannel {
  on<E extends keyof RoomEvents>(
    event: E,
    handler: (payload: RoomEvents[E]) => void,
  ): void;
  /** `onReply` gets the reason if the server refuses, and otherwise `null`. */
  push<R extends keyof RoomRequests>(
    request: R,
    payload: RoomRequests[R],
    onReply?: (refusal: string | null) => void,
  ): void;
}

export interface ConnectionListener {
  /** The user is in the room, for the first time or again. */
  onJoined(token: string): void;
  /** The user is not in the room, and nothing more happens until `join`. */
  onRefused(reason: string): void;
  /** The connection is gone for now. It comes back by itself. */
  onLost(): void;
}

/** Keeps the user connected to a room. */
export class RoomConnection implements RoomChannel {
  readonly #topic: string;
  readonly #listener: ConnectionListener;
  readonly #socket = new Socket("/socket");
  readonly #handlers: [string, (payload: unknown) => void][] = [];
  #channel: Channel | null = null;

  constructor(roomId: string, listener: ConnectionListener) {
    this.#topic = `room:${roomId}`;
    this.#listener = listener;
  }

  /** `token` is asked for again whenever the connection was lost. */
  join(name: string, token: () => string | null): void {
    this.close();
    const params = () => ({ name, token: token() });
    const channel = this.#socket.channel(this.#topic, params);
    this.#channel = channel;
    for (const [event, handler] of this.#handlers) channel.on(event, handler);
    channel.onError(() => this.#listener.onLost());
    channel
      .join()
      .receive("ok", (reply) => {
        this.#listener.onJoined((reply as { token: string }).token);
      })
      .receive("error", (reply) => this.#refuse(reasonOf(reply)));
    this.#socket.connect();
  }

  on<E extends keyof RoomEvents>(
    event: E,
    handler: (payload: RoomEvents[E]) => void,
  ): void {
    this.#handlers.push([event, handler as (payload: unknown) => void]);
  }

  push<R extends keyof RoomRequests>(
    request: R,
    payload: RoomRequests[R],
    onReply?: (refusal: string | null) => void,
  ): void {
    this.#channel
      ?.push(request, payload)
      .receive("ok", () => onReply?.(null))
      .receive("error", (reply) => {
        const reason = reasonOf(reply);
        // The room is gone, although the connection is fine.
        if (reason === "not_found") this.#refuse(reason);
        else onReply?.(reason);
      });
  }

  /** Disconnects, without a word to the listener. */
  close(): void {
    this.#channel?.leave();
    this.#channel = null;
    this.#socket.disconnect();
  }

  #refuse(reason: string): void {
    // Otherwise the channel keeps trying.
    this.close();
    this.#listener.onRefused(reason);
  }
}

function reasonOf(reply: unknown): string {
  return String((reply as { reason?: unknown }).reason);
}

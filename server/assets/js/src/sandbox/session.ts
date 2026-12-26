import type { Sim } from "../sim";
import {
  decodeState,
  decodeTrace,
  encodePlan,
  type Frame,
  type Pose,
} from "../wire";
import {
  buildFrame,
  type Controls,
  type TickKind,
  takeTurn,
  tickKind,
} from "./planning";
import { interpolate, poseAt } from "./playback";

const PLAYER = 0;

// After a stall, such as a hidden tab, drop the time that was missed.
const MAX_CATCH_UP_SECONDS = 0.25;

export type Phase = "planning" | "action" | "replay";

export interface SessionOptions {
  tickRate: number;
  playbackSpeed: number;
}

/** A slice as planned or as played: `path[n]` is the pose at tick `n`. */
interface Slice {
  index: number;
  path: Pose[];
  kinds: TickKind[];
}

/**
 * A single-player match from the first spawn: plan a slice, commit it, watch
 * it, plan the next. `sim` must stay initialised with the same config.
 */
export class Session {
  readonly ticksPerSlice: number;
  readonly #sim: Sim;
  readonly #options: SessionOptions;
  readonly #turnCap: number;

  #phase: Phase = "planning";
  #startState!: Uint8Array;
  #ghostState!: Uint8Array;
  #frames!: Frame[];
  #planned!: Slice;
  #played: Slice | null = null;

  // The ghost before the latest tick, to draw it moving between ticks.
  #previousGhost!: Pose;
  #pendingTurn = { yaw: 0, pitch: 0 };
  // Ticks owed to the ghost walk, or the position in the playback.
  #clock = 0;

  constructor(sim: Sim, options: SessionOptions) {
    this.#sim = sim;
    this.#options = options;
    this.ticksPerSlice = sim.ticksPerSlice();
    this.#turnCap = sim.turnCap();
    this.#startSlice(sim.initialState(1));
  }

  get phase(): Phase {
    return this.#phase;
  }

  /** The slice on screen: the one being planned or the one being watched. */
  get slice(): Readonly<Slice> {
    return this.#phase === "planning" || !this.#played
      ? this.#planned
      : this.#played;
  }

  /** The playback position in ticks, or `null` while planning. */
  get playhead(): number | null {
    return this.#phase === "planning" ? null : this.#clock;
  }

  /** What to look at right now, between ticks. */
  get pose(): Pose {
    return this.#phase === "planning"
      ? interpolate(this.#previousGhost, this.#ghost, this.#clock)
      : poseAt(this.slice.path, this.#clock);
  }

  /** Queues a turn of the ghost's view, in centidegrees. */
  turn(yaw: number, pitch: number): void {
    if (this.#phase !== "planning" || this.#isFull) return;
    this.#pendingTurn.yaw += yaw;
    this.#pendingTurn.pitch += pitch;
  }

  /** Lets wall-clock time pass. `poll` is called once per planning tick. */
  update(seconds: number, poll: () => Controls): void {
    const { tickRate, playbackSpeed } = this.#options;
    if (this.#phase !== "planning") {
      this.#clock += seconds * tickRate * playbackSpeed;
      if (this.#clock >= this.ticksPerSlice) this.#enter("planning");
      return;
    }
    this.#clock += Math.min(seconds, MAX_CATCH_UP_SECONDS) * tickRate;
    while (this.#clock >= 1) {
      this.#clock -= 1;
      this.#previousGhost = this.#ghost;
      this.#step(poll());
    }
  }

  /** Clears the plan and puts the ghost back at the start of the slice. */
  rewind(): void {
    if (this.#phase === "planning") this.#startSlice(this.#startState);
  }

  /** Plays the planned slice for real and starts watching it. */
  commit(): void {
    if (this.#phase !== "planning") return;
    const { index, path, kinds } = this.#planned;
    const plan = encodePlan(this.#frames);
    const { state, trace } = this.#sim.resolve(this.#startState, [plan]);
    this.#played = {
      index,
      path: [path[0], ...decodeTrace(trace, PLAYER)],
      kinds,
    };
    this.#startSlice(state);
    this.#enter("action");
  }

  /** Watches the last played slice, from its start. Keeps the plan. */
  replay(): void {
    if (!this.#played) return;
    this.#enter(this.#phase === "planning" ? "replay" : this.#phase);
  }

  get #ghost(): Pose {
    const { path } = this.#planned;
    return path[path.length - 1];
  }

  get #isFull(): boolean {
    return this.#frames.length >= this.ticksPerSlice;
  }

  #enter(phase: Phase): void {
    this.#phase = phase;
    this.#clock = 0;
    this.#previousGhost = this.#ghost;
    this.#pendingTurn = { yaw: 0, pitch: 0 };
  }

  #startSlice(state: Uint8Array): void {
    const { sliceIndex, players } = decodeState(state);
    this.#startState = state;
    this.#ghostState = state;
    this.#frames = [];
    this.#planned = { index: sliceIndex, path: [players[PLAYER]], kinds: [] };
    this.#enter("planning");
  }

  #step(controls: Controls): void {
    if (this.#isFull) {
      this.#pendingTurn = { yaw: 0, pitch: 0 };
      return;
    }
    const ghost = this.#ghost;
    const [turn, rest] = takeTurn(this.#pendingTurn, this.#turnCap);
    // A slice that starts in mid-air stays frozen until the first input.
    const falling = !ghost.grounded && this.#frames.length > 0;
    const frame = buildFrame(controls, turn, falling);
    if (!frame) return;

    const plan = encodePlan([frame]);
    const preview = this.#sim.preview(this.#ghostState, PLAYER, plan);
    const [moved] = decodeTrace(preview.trace, 0);
    if (frame.pitch !== 0 && moved.pitch === ghost.pitch) {
      // Looking further up or down than the simulation allows costs no time.
      this.#pendingTurn.pitch = 0;
      this.#step(controls);
      return;
    }

    this.#pendingTurn = rest;
    this.#ghostState = preview.state;
    this.#frames.push(frame);
    this.#planned.path.push(moved);
    this.#planned.kinds.push(tickKind(frame, ghost.grounded));
  }
}

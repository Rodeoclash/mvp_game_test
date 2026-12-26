import type { Sim } from "../sim";
import {
  decodeState,
  decodeTrace,
  encodePlan,
  type Frame,
  MAX_FRAME_TURN,
  MAX_PITCH,
  type Pose,
  type Turn,
} from "../wire";
import {
  type Controls,
  clampTurn,
  IDLE,
  spendsTime,
  type TickKind,
  takeTurn,
  tickKind,
} from "./planning";
import { interpolate, poseAt, wrapYaw, yawBetween } from "./playback";

const PLAYER = 0;
// Nothing random happens to a player who is alone.
const SEED = 0n;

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
  // The turn of the hand that no frame carries yet.
  #pendingTurn!: Turn;
  // Ticks owed to the ghost walk, or the position in the playback.
  #clock = 0;

  constructor(sim: Sim, options: SessionOptions) {
    this.#sim = sim;
    this.#options = options;
    this.ticksPerSlice = sim.ticksPerSlice();
    this.#turnCap = Math.min(sim.turnCap(), MAX_FRAME_TURN);
    this.#startSlice(sim.initialState(1, SEED));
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

  /**
   * What to look at right now, between ticks. While planning, the view follows
   * the hand ahead of the ghost, by at most what one tick can turn.
   */
  get pose(): Pose {
    if (this.#phase !== "planning") return poseAt(this.slice.path, this.#clock);
    const ghost = this.#ghost;
    const pose = interpolate(this.#previousGhost, ghost, this.#clock);
    // Measured from the drawn pose, so that spending a tick does not show.
    const lead = clampTurn(
      {
        yaw: yawBetween(pose.yaw, ghost.yaw) + this.#pendingTurn.yaw,
        pitch: ghost.pitch - pose.pitch + this.#pendingTurn.pitch,
      },
      this.#turnCap,
    );
    pose.yaw = wrapYaw(pose.yaw + lead.yaw);
    pose.pitch += lead.pitch;
    return pose;
  }

  /**
   * Turns the view, in centidegrees. On the spot this spends a tick for each
   * full turn cap, however long the hand takes. Anything less waits for the
   * next tick spent for any reason.
   */
  turn(yaw: number, pitch: number): void {
    if (this.#phase !== "planning" || this.#isFull) return;
    const pending = this.#pendingTurn;
    const { pitch: from } = this.#ghost;
    const to = from + pending.pitch + pitch;
    this.#pendingTurn = {
      yaw: pending.yaw + yaw,
      pitch: Math.max(-MAX_PITCH, Math.min(MAX_PITCH, to)) - from,
    };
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
    // Ends the plan with the view that the player sees.
    const [{ yaw, pitch }] = takeTurn(this.#pendingTurn, this.#turnCap);
    if (yaw !== 0 || pitch !== 0) this.#spendTick(IDLE);
    const { index, path, kinds } = this.#planned;
    const plan = encodePlan(this.#frames);
    const { state, trace } = this.#sim.resolve(this.#startState, [plan]);
    this.#played = {
      index,
      path: [path[0], ...posesOf(trace, PLAYER)],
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
  }

  #startSlice(state: Uint8Array): void {
    const { sliceIndex, players } = decodeState(state);
    this.#startState = state;
    this.#ghostState = state;
    this.#frames = [];
    this.#pendingTurn = { yaw: 0, pitch: 0 };
    this.#planned = {
      index: sliceIndex,
      path: [players[PLAYER].pose],
      kinds: [],
    };
    this.#enter("planning");
  }

  #step(controls: Controls): void {
    if (this.#isFull) return;
    // A slice that starts in mid-air stays frozen until the first input.
    const falling = !this.#ghost.grounded && this.#frames.length > 0;
    if (falling || spendsTime(controls) || this.#owesFullTurn) {
      this.#spendTick(controls);
    }
  }

  get #owesFullTurn(): boolean {
    const pending = this.#pendingTurn;
    if (Math.hypot(pending.yaw, pending.pitch) < this.#turnCap) return false;
    // With a tiny cap, a tick can round down to no turn at all.
    const [{ yaw, pitch }] = takeTurn(pending, this.#turnCap);
    return yaw !== 0 || pitch !== 0;
  }

  /** Adds a frame to the plan, with as much of the pending turn as fits. */
  #spendTick(controls: Controls): void {
    const { forward, strafe, jump } = controls;
    const [turn, rest] = takeTurn(this.#pendingTurn, this.#turnCap);
    const frame = { forward, strafe, jump, ...turn };
    const plan = encodePlan([frame]);
    const preview = this.#sim.preview(this.#ghostState, PLAYER, plan);
    this.#planned.kinds.push(tickKind(controls, this.#ghost.grounded));
    this.#planned.path.push(...posesOf(preview.trace, 0));
    this.#ghostState = preview.state;
    this.#frames.push(frame);
    // No later tick can carry the rest of a turn that outlasts the slice.
    this.#pendingTurn = this.#isFull ? { yaw: 0, pitch: 0 } : rest;
  }
}

/** The pose of the player at index `player` after each tick of `trace`. */
function posesOf(trace: Uint8Array, player: number): Pose[] {
  return decodeTrace(trace).map(({ players }) => players[player].pose);
}

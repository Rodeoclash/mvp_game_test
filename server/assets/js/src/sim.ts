// Mirrors sim/src/abi.rs and server/lib/fps_game/sim.ex. Change them together.

import { fetchOk } from "./http";
import { dataView, readVec3, type Turn, type Vec3, type Zone } from "./wire";

const ERROR_NAMES: Record<number, string> = {
  1: "not_initialised",
  2: "bad_config",
  3: "bad_map",
  4: "bad_state",
  5: "bad_plan_encoding",
  6: "bad_player_count",
  7: "plan_too_long",
  8: "plan_bad_move",
  9: "plan_bad_flags",
  10: "plan_turn_rate",
  11: "bad_player_index",
  12: "plan_bad_zone",
  13: "plan_no_time_for_zone",
  14: "plan_bad_throw",
  15: "bad_bot_style",
  16: "bad_trace",
};

/** How a bot can play. The simulation knows them by these positions. */
export const BOT_STYLES = [
  "camper",
  "rusher",
  "strafer",
  "peeker",
  "sieger",
  "adaptive",
  "human",
] as const;

export type BotStyle = (typeof BOT_STYLES)[number];

const HASH_BYTES = 8;
const STATE_LEN_BYTES = 4;
const BOT_PLAN_LEN_BYTES = 4;
const PATH_HEADER_BYTES = 4;
const PATH_POINT_BYTES = 12;
const TRAIL_COUNT_BYTES = 2;
const TRAIL_HEADER_BYTES = 6;

/** A function about the plan of one player for a state. */
type PlanCall = (
  statePtr: number,
  stateLen: number,
  player: number,
  planPtr: number,
  planLen: number,
) => number;

interface SimExports {
  memory: WebAssembly.Memory;
  sim_abi_version(): number;
  sim_alloc(len: number): number;
  sim_free(ptr: number, len: number): void;
  sim_init(
    configPtr: number,
    configLen: number,
    mapPtr: number,
    mapLen: number,
  ): number;
  sim_ticks_per_slice(): number;
  sim_turn_cap(): number;
  sim_aim_ticks(
    statePtr: number,
    stateLen: number,
    player: number,
    frames: number,
    x: number,
    y: number,
    z: number,
    radius: number,
  ): number;
  sim_trails(tracePtr: number, traceLen: number, player: number): number;
  sim_initial_state(playerCount: number, seed: bigint): number;
  sim_aim(
    statePtr: number,
    stateLen: number,
    player: number,
    yawDelta: number,
    pitchDelta: number,
  ): number;
  sim_grenade_path: PlanCall;
  sim_bot_plan(
    statePtr: number,
    stateLen: number,
    tracePtr: number,
    traceLen: number,
    player: number,
    style: number,
    memoryPtr: number,
    memoryLen: number,
  ): number;
  sim_burst: PlanCall;
  sim_validate_plan: PlanCall;
  sim_resolve(
    statePtr: number,
    stateLen: number,
    plansPtr: number,
    plansLen: number,
  ): number;
  sim_preview: PlanCall;
  sim_out_ptr(): number;
  sim_out_len(): number;
}

/** What a plan so far makes of the time that its player has banked. */
export interface Burst {
  /** Banked ticks that the plan has not spent. */
  left: number;
  /** The largest turn of the next frame, in centidegrees. */
  turnCap: number;
  /** Ticks that the plan banks for the next slice if nothing is added. */
  banks: number;
  /** Metres per second of the next frame if it walks. */
  walkSpeed: number;
}

/** Ticks that a zone has to be on a target before it fires at it. */
export interface AimTicks {
  /** For who stands still, with the target in the centre of the view. */
  now: number;
  /** The same for who walks. */
  walking: number;
  /** For the worst of all zones, so the same for every one. */
  worst: number;
  /** Metres from the eye to the anchor, which count in all of these. */
  distance: number;
}

/**
 * A stretch of where a player went in a slice, during which another one had it in
 * sight. There is one for each time that it was.
 */
export interface Trail {
  player: number;
  /** The index of the tick after which it was at the first place of the path. */
  firstTick: number;
  /** Whether it was seen to die, which was at the end of the path. */
  died: boolean;
  /** The feet after each tick. */
  path: readonly Vec3[];
}

/** What a bot does, and what it wants to be told with the next state. */
export interface BotPlan {
  plan: Uint8Array;
  /** Opaque. */
  memory: Uint8Array;
}

/** The outcome of a preview. `trace` covers only the previewed player. */
export interface Preview {
  state: Uint8Array;
  trace: Uint8Array;
  /** Whether the zone that is up at the end of the plan is live in `state`. */
  zoneLive: boolean;
}

/** The outcome of one slice. `hash` is 16 lowercase hex digits. */
export interface Resolved {
  state: Uint8Array;
  trace: Uint8Array;
  hash: string;
}

/** The simulation refused an input. `name` says why. */
export class SimError extends Error {
  readonly code: number;

  constructor(code: number, name: string) {
    super(`simulation error: ${name}`);
    this.code = code;
    this.name = name;
  }
}

/**
 * One instance of the simulation core. States, plans and traces are bytes in
 * the formats of `wire.ts`. Pass states back unchanged.
 */
export class Sim {
  readonly #exports: SimExports;

  constructor(instance: WebAssembly.Instance) {
    this.#exports = instance.exports as unknown as SimExports;
  }

  abiVersion(): number {
    return this.#exports.sim_abi_version();
  }

  /** Loads the config and map. Every other simulation call needs this first. */
  init(config: Uint8Array, map: Uint8Array): void {
    const configPtr = this.#copyIn(config);
    const mapPtr = this.#copyIn(map);
    const code = this.#exports.sim_init(
      configPtr,
      config.length,
      mapPtr,
      map.length,
    );
    this.#exports.sim_free(configPtr, config.length);
    this.#exports.sim_free(mapPtr, map.length);
    check(code);
  }

  /** Ticks in one slice, the most that a plan can take. 0 before `init`. */
  ticksPerSlice(): number {
    return this.#exports.sim_ticks_per_slice();
  }

  /**
   * Largest turn of a tick outside a burst, in centidegrees. 0 before
   * `init`. `burst` tells that of a certain frame.
   */
  turnCap(): number {
    // Can use all 32 bits, which WASM returns as a signed integer.
    return this.#exports.sim_turn_cap() >>> 0;
  }

  /**
   * How long `zone` takes to aim for the player at index `player` from where it is in
   * `state`, if it goes up after `frames` frames of a slice. One from the slice before
   * has all of the slice, so 0 frames.
   */
  aimTicks(
    state: Uint8Array,
    player: number,
    { anchor, radius }: Zone,
    frames: number,
  ): AimTicks {
    const ptr = this.#copyIn(state);
    const code = this.#exports.sim_aim_ticks(
      ptr,
      state.length,
      player,
      frames,
      anchor.x,
      anchor.y,
      anchor.z,
      radius,
    );
    this.#exports.sim_free(ptr, state.length);
    check(code);
    const view = dataView(this.#outputView());
    return {
      now: view.getUint32(0, true),
      walking: view.getUint32(4, true),
      // What it would be with the whole slice sits before the worst, and the ticks
      // that the zone gets after it.
      worst: view.getUint32(12, true),
      distance: view.getFloat32(20, true),
    };
  }

  /**
   * Where the others went in the slice of `trace`, as far as the player at index
   * `player` is shown that while planning the next one. By player, then by time.
   */
  trails(trace: Uint8Array, player: number): Trail[] {
    const ptr = this.#copyIn(trace);
    const code = this.#exports.sim_trails(ptr, trace.length, player);
    this.#exports.sim_free(ptr, trace.length);
    check(code);
    const view = dataView(this.#outputView());
    let offset = TRAIL_COUNT_BYTES;
    return Array.from({ length: view.getUint16(0, true) }, () => {
      const start = offset + TRAIL_HEADER_BYTES;
      const count = view.getUint16(offset + 4, true);
      const trail = {
        player: view.getUint8(offset),
        died: view.getUint8(offset + 1) === 1,
        firstTick: view.getUint16(offset + 2, true),
        path: Array.from({ length: count }, (_, i) =>
          readVec3(view, start + PATH_POINT_BYTES * i),
        ),
      };
      offset = start + PATH_POINT_BYTES * count;
      return trail;
    });
  }

  /**
   * The state at match start, with player `i` standing at spawn `i`. All
   * randomness of the match follows from `seed`, an unsigned 64-bit integer.
   */
  initialState(playerCount: number, seed: bigint): Uint8Array {
    check(this.#exports.sim_initial_state(playerCount, seed));
    return this.#outputView().slice();
  }

  /**
   * The point of the level under the crosshair of the player at index `player`. Where
   * the view goes into the sky, a point along it. The view is first turned by `turn`,
   * as a frame would turn it, for a hand that is ahead of the state.
   */
  aim(
    state: Uint8Array,
    player: number,
    turn: Turn = { yaw: 0, pitch: 0 },
  ): Vec3 {
    const ptr = this.#copyIn(state);
    const code = this.#exports.sim_aim(
      ptr,
      state.length,
      player,
      turn.yaw,
      turn.pitch,
    );
    this.#exports.sim_free(ptr, state.length);
    check(code);
    return readVec3(dataView(this.#outputView()), 0);
  }

  /**
   * Where the grenade that `plan` throws is after each tick from the throw on. It
   * goes off at the last place. Empty if the plan has no throw. Does not ask
   * whether the player has a grenade.
   */
  grenadePath(state: Uint8Array, player: number, plan: Uint8Array): Vec3[] {
    this.#callWithPlan(this.#exports.sim_grenade_path, state, player, plan);
    const view = dataView(this.#outputView());
    return Array.from({ length: view.getUint32(0, true) }, (_, i) =>
      readVec3(view, PATH_HEADER_BYTES + PATH_POINT_BYTES * i),
    );
  }

  /**
   * What a bot does that plays the player at index `player`. `trace` is that of the
   * slice that ended with `state`, or empty in the first one of a match. `memory` is
   * what its last answer said, or empty at first.
   */
  botPlan(
    state: Uint8Array,
    trace: Uint8Array,
    player: number,
    style: BotStyle,
    memory = new Uint8Array(),
  ): BotPlan {
    const statePtr = this.#copyIn(state);
    const tracePtr = this.#copyIn(trace);
    const memoryPtr = this.#copyIn(memory);
    const code = this.#exports.sim_bot_plan(
      statePtr,
      state.length,
      tracePtr,
      trace.length,
      player,
      BOT_STYLES.indexOf(style),
      memoryPtr,
      memory.length,
    );
    this.#exports.sim_free(statePtr, state.length);
    this.#exports.sim_free(tracePtr, trace.length);
    this.#exports.sim_free(memoryPtr, memory.length);
    check(code);
    const output = this.#outputView();
    const planEnd = BOT_PLAN_LEN_BYTES + dataView(output).getUint32(0, true);
    return {
      plan: output.slice(BOT_PLAN_LEN_BYTES, planEnd),
      memory: output.slice(planEnd),
    };
  }

  /**
   * Throws a `SimError` if a plan of the player at index `player` for the slice
   * that begins with `state` breaks a rule.
   */
  validatePlan(state: Uint8Array, player: number, plan: Uint8Array): void {
    this.#callWithPlan(this.#exports.sim_validate_plan, state, player, plan);
  }

  /**
   * What `plan` so far makes of the time that the player at index `player` has
   * banked in `state`.
   */
  burst(state: Uint8Array, player: number, plan: Uint8Array): Burst {
    this.#callWithPlan(this.#exports.sim_burst, state, player, plan);
    const view = dataView(this.#outputView());
    return {
      left: view.getUint32(0, true),
      turnCap: view.getUint32(4, true),
      banks: view.getUint32(8, true),
      walkSpeed: view.getFloat32(12, true),
    };
  }

  /** Plays one slice. `plans` holds one plan per player, in player order. */
  resolve(state: Uint8Array, plans: Uint8Array[]): Resolved {
    const plansLen = plans.reduce((total, plan) => total + plan.length, 0);
    const statePtr = this.#copyIn(state);
    const plansPtr = this.#alloc(plansLen);
    const plansView = this.#view(plansPtr, plansLen);
    let offset = 0;
    for (const plan of plans) {
      plansView.set(plan, offset);
      offset += plan.length;
    }
    const code = this.#exports.sim_resolve(
      statePtr,
      state.length,
      plansPtr,
      plansLen,
    );
    this.#exports.sim_free(statePtr, state.length);
    this.#exports.sim_free(plansPtr, plansLen);
    check(code);

    const output = this.#outputView();
    const view = dataView(output);
    const hash = view.getBigUint64(0, true).toString(16).padStart(16, "0");
    const stateStart = HASH_BYTES + STATE_LEN_BYTES;
    const stateEnd = stateStart + view.getUint32(HASH_BYTES, true);
    return {
      state: output.slice(stateStart, stateEnd),
      trace: output.slice(stateEnd),
      hash,
    };
  }

  /**
   * Advances the player at index `player` by exactly the frames in `plan`,
   * without ending the slice. Everyone else stays as they are and blocks the way,
   * and nobody fires. Previewing two plans in turn equals previewing their
   * concatenation. Only the length of each plan is limited, not the total. A throw is
   * not made.
   */
  preview(state: Uint8Array, player: number, plan: Uint8Array): Preview {
    this.#callWithPlan(this.#exports.sim_preview, state, player, plan);
    const output = this.#outputView();
    const stateEnd = STATE_LEN_BYTES + dataView(output).getUint32(0, true);
    return {
      state: output.slice(STATE_LEN_BYTES, stateEnd),
      zoneLive: output[stateEnd] === 1,
      trace: output.slice(stateEnd + 1),
    };
  }

  #callWithPlan(
    call: PlanCall,
    state: Uint8Array,
    player: number,
    plan: Uint8Array,
  ): void {
    const statePtr = this.#copyIn(state);
    const planPtr = this.#copyIn(plan);
    const code = call(statePtr, state.length, player, planPtr, plan.length);
    this.#exports.sim_free(statePtr, state.length);
    this.#exports.sim_free(planPtr, plan.length);
    check(code);
  }

  // WASM returns pointers as signed 32-bit integers.
  #alloc(len: number): number {
    return this.#exports.sim_alloc(len) >>> 0;
  }

  #copyIn(bytes: Uint8Array): number {
    const ptr = this.#alloc(bytes.length);
    this.#view(ptr, bytes.length).set(bytes);
    return ptr;
  }

  #outputView(): Uint8Array {
    const ptr = this.#exports.sim_out_ptr() >>> 0;
    return this.#view(ptr, this.#exports.sim_out_len());
  }

  // Only valid until the next call: growing the memory replaces its buffer.
  #view(ptr: number, len: number): Uint8Array {
    return new Uint8Array(this.#exports.memory.buffer, ptr, len);
  }
}

export async function instantiateSim(bytes: BufferSource): Promise<Sim> {
  const { instance } = await WebAssembly.instantiate(bytes, {});
  return new Sim(instance);
}

export async function loadSim(url: string): Promise<Sim> {
  const response = await fetchOk(url);
  return instantiateSim(await response.arrayBuffer());
}

function check(code: number): void {
  if (code === 0) return;
  const name = ERROR_NAMES[code];
  if (name === undefined) {
    throw new Error(`unknown simulation status code ${code}`);
  }
  throw new SimError(code, name);
}

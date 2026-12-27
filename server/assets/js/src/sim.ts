// Mirrors sim/src/abi.rs and server/lib/fps_game/sim.ex. Change them together.

import { fetchOk } from "./http";
import { dataView, readVec3, type Turn, type Vec3 } from "./wire";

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
  13: "plan_over_budget",
  14: "plan_bad_target",
  15: "bad_bot_style",
};

/** How a bot can play. The simulation knows them by these positions. */
export const BOT_STYLES = [
  "camper",
  "rusher",
  "strafer",
  "peeker",
  "sieger",
] as const;

export type BotStyle = (typeof BOT_STYLES)[number];

const HASH_BYTES = 8;
const STATE_LEN_BYTES = 4;
const PATH_HEADER_BYTES = 4;
const PATH_POINT_BYTES = 12;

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
  sim_zone_reserved_ticks(radius: number): number;
  sim_grenade_reserved_ticks(): number;
  sim_initial_state(playerCount: number, seed: bigint): number;
  sim_aim(
    statePtr: number,
    stateLen: number,
    player: number,
    yawDelta: number,
    pitchDelta: number,
  ): number;
  sim_grenade_path(
    statePtr: number,
    stateLen: number,
    player: number,
    x: number,
    y: number,
    z: number,
  ): number;
  sim_bot_plan(
    statePtr: number,
    stateLen: number,
    player: number,
    style: number,
  ): number;
  sim_validate_plan(planPtr: number, planLen: number): number;
  sim_resolve(
    statePtr: number,
    stateLen: number,
    plansPtr: number,
    plansLen: number,
  ): number;
  sim_preview(
    statePtr: number,
    stateLen: number,
    player: number,
    planPtr: number,
    planLen: number,
  ): number;
  sim_out_ptr(): number;
  sim_out_len(): number;
}

/** The outcome of a preview. `trace` covers only the previewed player. */
export interface Preview {
  state: Uint8Array;
  trace: Uint8Array;
  /** Whether the plan's zone is live in `state`. */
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

  /** Ticks in one slice, the most frames a plan can have. 0 before `init`. */
  ticksPerSlice(): number {
    return this.#exports.sim_ticks_per_slice();
  }

  /** Largest view delta per tick, in centidegrees. 0 before `init`. */
  turnCap(): number {
    // Can use all 32 bits, which WASM returns as a signed integer.
    return this.#exports.sim_turn_cap() >>> 0;
  }

  /** Ticks that a zone of `radius` metres takes from the frames of its plan. */
  zoneReservedTicks(radius: number): number {
    check(this.#exports.sim_zone_reserved_ticks(radius));
    return dataView(this.#outputView()).getUint32(0, true);
  }

  /** Ticks that a throw takes from the frames of its plan. 0 before `init`. */
  grenadeReservedTicks(): number {
    return this.#exports.sim_grenade_reserved_ticks();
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
   * The point of the level under the crosshair of the player at index `player`,
   * or `null` if there is none. The view is first turned by `turn`, as a frame
   * would turn it, for a hand that is ahead of the state.
   */
  aim(
    state: Uint8Array,
    player: number,
    turn: Turn = { yaw: 0, pitch: 0 },
  ): Vec3 | null {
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
    const output = this.#outputView();
    return output.length === 0 ? null : readVec3(dataView(output), 0);
  }

  /**
   * Where a grenade that the player at index `player` throws at `target` as the
   * next slice begins is after each tick. It goes off at the last place. Does not
   * ask whether the player has one.
   */
  grenadePath(state: Uint8Array, player: number, target: Vec3): Vec3[] {
    const ptr = this.#copyIn(state);
    const code = this.#exports.sim_grenade_path(
      ptr,
      state.length,
      player,
      target.x,
      target.y,
      target.z,
    );
    this.#exports.sim_free(ptr, state.length);
    check(code);
    const view = dataView(this.#outputView());
    return Array.from({ length: view.getUint32(0, true) }, (_, i) =>
      readVec3(view, PATH_HEADER_BYTES + PATH_POINT_BYTES * i),
    );
  }

  /** The plan of a bot that plays the player at index `player`. */
  botPlan(state: Uint8Array, player: number, style: BotStyle): Uint8Array {
    const ptr = this.#copyIn(state);
    const code = this.#exports.sim_bot_plan(
      ptr,
      state.length,
      player,
      BOT_STYLES.indexOf(style),
    );
    this.#exports.sim_free(ptr, state.length);
    check(code);
    return this.#outputView().slice();
  }

  /** Throws a `SimError` if one player's encoded plan breaks a rule. */
  validatePlan(plan: Uint8Array): void {
    const ptr = this.#copyIn(plan);
    const code = this.#exports.sim_validate_plan(ptr, plan.length);
    this.#exports.sim_free(ptr, plan.length);
    check(code);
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
   * without ending the slice. Everyone else stays as they are and blocks the
   * way, and nobody fires. Previewing two plans in turn equals previewing their
   * concatenation, if both name the same zone. Only the length of each plan is
   * limited, not the total.
   */
  preview(state: Uint8Array, player: number, plan: Uint8Array): Preview {
    const statePtr = this.#copyIn(state);
    const planPtr = this.#copyIn(plan);
    const code = this.#exports.sim_preview(
      statePtr,
      state.length,
      player,
      planPtr,
      plan.length,
    );
    this.#exports.sim_free(statePtr, state.length);
    this.#exports.sim_free(planPtr, plan.length);
    check(code);
    const output = this.#outputView();
    const stateEnd = STATE_LEN_BYTES + dataView(output).getUint32(0, true);
    return {
      state: output.slice(STATE_LEN_BYTES, stateEnd),
      zoneLive: output[stateEnd] === 1,
      trace: output.slice(stateEnd + 1),
    };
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

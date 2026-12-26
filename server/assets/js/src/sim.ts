// Mirrors sim/src/abi.rs and server/lib/fps_game/sim.ex. Change them together.

import { fetchOk } from "./http";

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
};

const HASH_BYTES = 8;
const STATE_LEN_BYTES = 4;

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
  sim_initial_state(playerCount: number): number;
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

  /** The state at match start, with player `i` standing at spawn `i`. */
  initialState(playerCount: number): Uint8Array {
    check(this.#exports.sim_initial_state(playerCount));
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
    const hash = new DataView(output.buffer, output.byteOffset)
      .getBigUint64(0, true)
      .toString(16)
      .padStart(16, "0");
    return { ...copyStateAndTrace(output.subarray(HASH_BYTES)), hash };
  }

  /**
   * Advances the player at index `player` by exactly the frames in `plan`,
   * without ending the slice. Everyone else stays as they are. Previewing two
   * plans in turn equals previewing their concatenation. Only the length of
   * each plan is limited, not the total.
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
    return copyStateAndTrace(this.#outputView());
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

// Reads `u32 state_len`, the state, then the trace.
function copyStateAndTrace(output: Uint8Array): Preview {
  const header = new DataView(output.buffer, output.byteOffset);
  const stateEnd = STATE_LEN_BYTES + header.getUint32(0, true);
  return {
    state: output.slice(STATE_LEN_BYTES, stateEnd),
    trace: output.slice(stateEnd),
  };
}

function check(code: number): void {
  if (code === 0) return;
  const name = ERROR_NAMES[code];
  if (name === undefined) {
    throw new Error(`unknown simulation status code ${code}`);
  }
  throw new SimError(code, name);
}

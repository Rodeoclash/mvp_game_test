import { Session, type SessionOptions } from "../game/session";
import type { Sim } from "../sim";
import { encodePlan, type Frame, MAX_FRAME_TURN } from "../wire";
import { type DummyKind, PLAYER, scriptFrames, sliceOfScript } from "./dummies";

// The same every time, so a change of constants is not mixed up with luck.
const SEED = 0n;

export interface SandboxOptions extends Omit<SessionOptions, "player"> {
  /** What the players after the user do. */
  dummies: readonly DummyKind[];
}

/**
 * A match of one user from the first spawn against scripted dummies. Resolves
 * each slice right here, as soon as it is committed.
 */
export class SandboxSession extends Session {
  readonly #sim: Sim;
  readonly #scripts: Frame[][];
  /** The start of the slice being planned. */
  #state: Uint8Array;

  constructor(sim: Sim, options: SandboxOptions) {
    const { dummies } = options;
    const state = sim.initialState(1 + dummies.length, SEED);
    super(
      sim,
      { ...options, player: PLAYER },
      { onCommit: (plan) => this.#resolve(plan) },
      state,
    );
    this.#sim = sim;
    this.#state = state;
    // They never stand idle in between, so they never have a burst.
    const turnCap = Math.min(sim.turnCap(), MAX_FRAME_TURN);
    this.#scripts = dummies.map((kind) =>
      scriptFrames(kind, options.tickRate, turnCap),
    );
  }

  #resolve(plan: Uint8Array): void {
    const { index } = this.slice;
    const plans = this.#scripts.map((script) =>
      encodePlan(sliceOfScript(script, index, this.ticksPerSlice)),
    );
    const { trace, state } = this.#sim.resolve(this.#state, [plan, ...plans]);
    this.#state = state;
    this.play(trace, state);
  }
}

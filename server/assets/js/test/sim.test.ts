import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, test } from "vitest";
import { instantiateSim, type Sim } from "../src/sim";

interface Golden {
  scenarios: {
    name: string;
    player_count: number;
    slices: { plans: string[]; hash: string }[];
  }[];
}

const wasm = readPriv("static/sim/sim.wasm");
const config = readPriv("sim_fixtures/config.json");
const map = readPriv("static/maps/arena01.json");
const golden: Golden = JSON.parse(
  new TextDecoder().decode(readPriv("sim_fixtures/golden.json")),
);

function readPriv(path: string): Uint8Array<ArrayBuffer> {
  return new Uint8Array(
    readFileSync(new URL(`../../../priv/${path}`, import.meta.url)),
  );
}

function plan(...frames: number[][]): Uint8Array {
  return Uint8Array.from([frames.length, 0, ...frames.flat()]);
}

/** Adds the idle frames that resolving plays after a short plan. */
function padToSlice(plan: Uint8Array): Uint8Array {
  const padded = new Uint8Array(2 + 7 * sim.ticksPerSlice());
  padded.set(plan);
  new DataView(padded.buffer).setUint16(0, sim.ticksPerSlice(), true);
  return padded;
}

const IDLE = [0, 0, 0, 0, 0, 0, 0];
const FORWARD = [1, 0, 0, 0, 0, 0, 0];

let sim: Sim;

beforeEach(async () => {
  sim = await instantiateSim(wasm);
  sim.init(config, map);
});

test("reports the ABI version", () => {
  expect(sim.abiVersion()).toBe(2);
});

test("reports the derived config", () => {
  expect(sim.ticksPerSlice()).toBe(60);
  expect(sim.turnCap()).toBe(600);
});

test.each(golden.scenarios)(
  "reproduces every golden hash of $name",
  (scenario) => {
    let state = sim.initialState(scenario.player_count);
    const hashes = scenario.slices.map((slice) => {
      const plans = slice.plans.map((hex) => Uint8Array.fromHex(hex));
      const resolved = sim.resolve(state, plans);
      state = resolved.state;
      return resolved.hash;
    });
    expect(hashes).toEqual(scenario.slices.map((slice) => slice.hash));
  },
);

test("preview equals resolve on the solo golden scenario", () => {
  const scenario = golden.scenarios.find(
    ({ name }) => name === "solo_walk_turn_jump",
  );
  if (!scenario) throw new Error("scenario is missing");

  let state = sim.initialState(1);
  for (const slice of scenario.slices) {
    const plans = slice.plans.map((hex) => Uint8Array.fromHex(hex));
    const resolved = sim.resolve(state, plans);
    const preview = sim.preview(state, 0, padToSlice(plans[0]));
    // The header differs: only resolving moves on to the next slice.
    expect(preview.state.slice(0, 7)).toEqual(state.slice(0, 7));
    expect(preview.state.slice(7)).toEqual(resolved.state.slice(7));
    expect(preview.trace).toEqual(resolved.trace);
    state = resolved.state;
  }
});

test("results survive later calls and memory growth", () => {
  const start = sim.initialState(1);
  const first = sim.resolve(start, [plan(FORWARD)]);
  const startCopy = start.slice();
  const firstCopy = structuredClone(first);

  const second = sim.resolve(first.state, [plan(FORWARD, FORWARD)]);
  expect(second.state).not.toEqual(first.state);
  // Too large for the current memory, so copying it in replaces the buffer.
  expect(() => sim.validatePlan(new Uint8Array(32 * 1024 * 1024))).toThrow();

  expect(start).toEqual(startCopy);
  expect(first).toEqual(firstCopy);
  expect(sim.resolve(start, [plan(FORWARD)])).toEqual(first);
});

describe("errors", () => {
  const emptyObject = new TextEncoder().encode("{}");

  test("not_initialised", async () => {
    const fresh = await instantiateSim(wasm);
    expect(() => fresh.initialState(1)).toThrow(
      expect.objectContaining({ name: "not_initialised", code: 1 }),
    );
  });

  test.each<[string, number, () => unknown]>([
    ["bad_config", 2, () => sim.init(emptyObject, map)],
    ["bad_map", 3, () => sim.init(config, emptyObject)],
    ["bad_state", 4, () => sim.resolve(new Uint8Array(3), [plan()])],
    ["bad_plan_encoding", 5, () => sim.resolve(sim.initialState(2), [plan()])],
    ["bad_player_count", 6, () => sim.initialState(9)],
    [
      "plan_too_long",
      7,
      () => sim.validatePlan(plan(...Array<number[]>(61).fill(IDLE))),
    ],
    ["plan_bad_move", 8, () => sim.validatePlan(plan([2, 0, 0, 0, 0, 0, 0]))],
    ["plan_bad_flags", 9, () => sim.validatePlan(plan([0, 0, 2, 0, 0, 0, 0]))],
    [
      "plan_turn_rate",
      10,
      () => sim.validatePlan(plan([0, 0, 0, 0xff, 0x7f, 0, 0])),
    ],
    [
      "bad_player_index",
      11,
      () => sim.preview(sim.initialState(2), 2, plan(FORWARD)),
    ],
  ])("%s", (name, code, call) => {
    expect(call).toThrow(expect.objectContaining({ name, code }));
  });
});

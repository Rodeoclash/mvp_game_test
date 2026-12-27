import { expect, test } from "vitest";
import {
  DUMMY_KINDS,
  type DummyKind,
  scriptFrames,
  sliceOfScript,
} from "../../src/sandbox/dummies";
import { instantiateSim } from "../../src/sim";
import { decodeState, encodePlan } from "../../src/wire";
import { readPriv } from "../priv";

const wasm = readPriv("static/sim/sim.wasm");
const map = readPriv("static/maps/arena01.json");
const constants = JSON.parse(
  new TextDecoder().decode(readPriv("sim_fixtures/config.json")),
);
// Spawn 3 has open ground around it.
const DUMMY = 3;

async function simWith(changes: Record<string, number>) {
  const sim = await instantiateSim(wasm);
  const config = JSON.stringify({ ...constants, ...changes });
  sim.init(new TextEncoder().encode(config), map);
  return sim;
}

test.each(
  DUMMY_KINDS.flatMap((kind) => [
    { kind, changes: {} },
    // A turn cap of 700, which does not divide a quarter turn.
    { kind, changes: { turn_rate_deg_per_s: 420, action_seconds: 0.7 } },
    { kind, changes: { turn_rate_deg_per_s: 0.1 } },
  ]),
)("$kind only makes valid plans with $changes", async ({ kind, changes }) => {
  const sim = await simWith(changes);
  const script = scriptFrames(kind, constants.tick_rate, sim.turnCap());
  const ticks = sim.ticksPerSlice();
  // Nobody has banked anything at first, and neither does a dummy later on.
  const state = sim.initialState(1, 0n);
  for (let slice = 0; slice < 10; slice++) {
    sim.validatePlan(state, 0, encodePlan(sliceOfScript(script, slice, ticks)));
  }
});

/** Where the dummy stands after each slice, relative to its spawn. */
async function walk(kind: DummyKind, slices: number) {
  const sim = await simWith({});
  const script = scriptFrames(kind, constants.tick_rate, sim.turnCap());
  let state = sim.initialState(DUMMY + 1, 0n);
  const start = decodeState(state).players[DUMMY].pose;
  return Array.from({ length: slices }, (_, slice) => {
    const frames = sliceOfScript(script, slice, sim.ticksPerSlice());
    const idle = Array(DUMMY).fill(encodePlan([]));
    ({ state } = sim.resolve(state, [...idle, encodePlan(frames)]));
    const { x, y, z } = decodeState(state).players[DUMMY].pose;
    return { x: x - start.x, y: y - start.y, z: z - start.z };
  });
}

test("a strafing dummy goes left for a slice and comes back", async () => {
  const [left, back] = await walk("strafe", 2);
  expect(left.x).toBeCloseTo(-7, 0);
  expect(back.x).toBeCloseTo(0, 1);
});

test("a dummy walks a square across slices", async () => {
  // Four sides of 39 ticks and four turns of 15 take 216 ticks, and
  // 18 slices are five rounds.
  const places = await walk("square", 18);
  expect(Math.hypot(places[0].x, places[0].z)).toBeGreaterThan(4);
  const end = places[17];
  expect(end.x).toBeCloseTo(0, 1);
  expect(end.z).toBeCloseTo(0, 1);
});

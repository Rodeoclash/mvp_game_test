import { beforeEach, describe, expect, test } from "vitest";
import { BOT_STYLES, instantiateSim, type Sim } from "../src/sim";
import {
  decodeState,
  decodeTrace,
  encodePlan,
  type Tick,
  type Zone,
} from "../src/wire";
import { readPriv } from "./priv";

interface Golden {
  scenarios: {
    name: string;
    map: string;
    player_count: number;
    seed: string;
    slices: { plans: string[]; hash: string }[];
  }[];
}

const wasm = readPriv("static/sim/sim.wasm");
const config = readPriv("sim_fixtures/config.json");
const map = readPriv("static/maps/arena01.json");
const golden: Golden = JSON.parse(
  new TextDecoder().decode(readPriv("sim_fixtures/golden.json")),
);

function plan(...frames: number[][]): Uint8Array {
  return Uint8Array.from([frames.length, 0, 0, ...frames.flat()]);
}

/** Adds the idle frames that resolving plays after a short plan. */
function padToSlice(plan: Uint8Array): Uint8Array {
  const padded = new Uint8Array(3 + 7 * sim.ticksPerSlice());
  padded.set(plan);
  new DataView(padded.buffer).setUint16(0, sim.ticksPerSlice(), true);
  return padded;
}

/** Around the place 14 m in front of spawn 0 where player 2 starts. */
function zone(radius: number): Zone {
  return { anchor: { x: -16, y: 0.9, z: 2 }, radius };
}

const WALK = { forward: 1, strafe: 0, jump: false, yaw: 0, pitch: 0 };
const IDLE = [0, 0, 0, 0, 0, 0, 0];
const FORWARD = [1, 0, 0, 0, 0, 0, 0];

let sim: Sim;

beforeEach(async () => {
  sim = await instantiateSim(wasm);
  sim.init(config, map);
});

test("reports the ABI version", () => {
  expect(sim.abiVersion()).toBe(5);
});

test("reports the derived config", () => {
  expect(sim.ticksPerSlice()).toBe(60);
  expect(sim.turnCap()).toBe(600);
});

test.each(golden.scenarios)(
  "reproduces every golden hash of $name",
  (scenario) => {
    sim.init(config, readPriv(`static/maps/${scenario.map}.json`));
    let state = sim.initialState(
      scenario.player_count,
      BigInt(`0x${scenario.seed}`),
    );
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

  let state = sim.initialState(1, 0n);
  for (const slice of scenario.slices) {
    const plans = slice.plans.map((hex) => Uint8Array.fromHex(hex));
    const resolved = sim.resolve(state, plans);
    const preview = sim.preview(state, 0, padToSlice(plans[0]));
    // The header differs: only resolving moves on to the next slice.
    expect(preview.state.slice(0, 24)).toEqual(state.slice(0, 24));
    expect(preview.state.slice(24)).toEqual(resolved.state.slice(24));
    expect(preview.trace).toEqual(resolved.trace);
    state = resolved.state;
  }
});

test("results survive later calls and memory growth", () => {
  const start = sim.initialState(1, 0n);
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

test("reports what a zone costs", () => {
  expect(sim.zoneReservedTicks(0.5)).toBe(0);
  expect(sim.zoneReservedTicks(2.25)).toBe(24);
  expect(sim.zoneReservedTicks(4)).toBe(48);
  sim.validatePlan(encodePlan(Array(12).fill(WALK), zone(4)));
});

test("finds the point under the crosshair", () => {
  // Spawn 0 is at (-16, 0, 16), looks north and is 4 m from the west wall.
  const state = sim.initialState(1, 0n);
  const wall = sim.aim(state, 0, { yaw: 9000, pitch: 0 });
  expect(wall?.x).toBeCloseTo(-20, 3);
  expect(wall?.y).toBeCloseTo(1.6, 3);
  expect(wall?.z).toBeCloseTo(16, 3);
  expect(sim.aim(state, 0, { yaw: 0, pitch: -4500 })?.z).toBeCloseTo(14.4, 3);
  expect(sim.aim(state, 0, { yaw: 0, pitch: 8900 })).toBeNull();
  // The north wall is behind the ramp, whose slope is in the way.
  expect(sim.aim(state, 0)?.y).toBeCloseTo(1.6, 3);
});

test("a preview reports when the zone is live", () => {
  const state = sim.initialState(1, 0n);
  const live = sim.preview(state, 0, encodePlan([], zone(1)));
  expect(live).toMatchObject({ zoneLive: true, state });
  expect(sim.preview(state, 0, encodePlan([])).zoneLive).toBe(false);

  // Turning away at 6 degrees a tick, the anchor leaves the view past 45.
  const turn = { ...WALK, forward: 0, yaw: 600 };
  const plan = encodePlan(Array(15).fill(turn), zone(1));
  const away = sim.preview(state, 0, plan);
  expect(away.zoneLive).toBe(false);
  const ticks = decodeTrace(away.trace);
  expect(ticks.map(({ players }) => players[0].zoneLive)).toEqual([
    ...Array(7).fill(true),
    ...Array(8).fill(false),
  ]);
});

test("a watching player kills the enemy in its zone", () => {
  const start = sim.initialState(3, 1n);
  const plans = [encodePlan([], zone(1)), plan(), plan()];
  const { state, trace } = sim.resolve(start, plans);
  const ticks = decodeTrace(trace);
  const events = (tick: Tick) => tick.events;

  const shots = ticks.flatMap(events).filter(({ kind }) => kind === "shot");
  expect(shots).toHaveLength(6);
  expect(ticks[0].events).toMatchObject([
    { kind: "shot", owner: 0, bullet: 0, point: { x: -16, z: 16 } },
  ]);
  expect(ticks[0].bullets).toMatchObject([{ id: 0, owner: 0 }]);
  expect(ticks[1].bullets[0].pos.z).toBeCloseTo(15, 1);

  // 13.6 m to the body at 1 m per tick.
  const hits = ticks.flatMap((tick, index) =>
    tick.events
      .filter((event) => event.kind === "hit")
      .map(({ victim, killed }) => [index, victim, killed]),
  );
  expect(hits).toEqual([
    [14, 2, false],
    [20, 2, false],
    [26, 2, false],
    [32, 2, true],
  ]);
  expect(ticks[31].players[2]).toMatchObject({ health: 25, alive: true });
  expect(ticks[32].players[2]).toMatchObject({ health: 0, alive: false });
  expect(ticks[59].players[0]).toMatchObject({ health: 100, zoneLive: true });
  expect(ticks.flatMap(events).at(-1)?.kind).toBe("impact");

  const end = decodeState(state);
  expect(end.sliceIndex).toBe(1);
  expect(end.bullets).toEqual([]);
  expect(end.players.map(({ frags }) => frags)).toEqual([1, 0, 0]);
  const victim = decodeState(start).players[2];
  expect(end.players[2]).toMatchObject({ health: 100, alive: true });
  expect(end.players[2].pose).not.toEqual(victim.pose);
});

test("bullets in flight are frozen between slices", () => {
  const constants = JSON.parse(new TextDecoder().decode(config));
  constants.player_health = 1000;
  sim.init(new TextEncoder().encode(JSON.stringify(constants)), map);
  const plans = [encodePlan([], zone(1)), plan(), plan()];
  const { state, trace } = sim.resolve(sim.initialState(3, 1n), plans);
  const { bullets, players } = decodeState(state);
  expect(bullets.map(({ id }) => id)).toEqual([8, 9]);
  expect(bullets).toMatchObject(decodeTrace(trace)[59].bullets);
  for (const { owner, vel } of bullets) {
    expect(owner).toBe(0);
    expect(Math.hypot(vel.x, vel.y, vel.z)).toBeCloseTo(60, 3);
  }
  // The last shot was on tick 54, and 5 of the 6 ticks after it have passed.
  expect(players[0].cooldown).toBe(1);
});

test("a throw flies as foretold, goes off and hurts, and cools down", () => {
  expect(sim.grenadeReservedTicks()).toBe(36);
  // The floor 10 m ahead of spawn 0, and 4 m short of player 2.
  const target = { x: -16, y: 0, z: 6 };
  const start = sim.initialState(3, 0n);
  const path = sim.grenadePath(start, 0, target);
  expect(path).toHaveLength(90);

  const throwing = encodePlan(Array(24).fill({ ...WALK, forward: 0 }), {
    target,
  });
  sim.validatePlan(throwing);
  const first = sim.resolve(start, [throwing, plan(), plan()]);
  const firstTicks = decodeTrace(first.trace);
  expect(firstTicks.map(({ grenades }) => grenades)).toEqual(
    path.slice(0, 60).map((pos, i) => [{ owner: 0, pos, fuse: 89 - i }]),
  );
  const between = decodeState(first.state);
  expect(between.grenades).toEqual([{ owner: 0, pos: path[59], fuse: 30 }]);
  expect(between.players).toHaveLength(3);

  const second = sim.resolve(first.state, [plan(), plan(), plan()]);
  const ticks = decodeTrace(second.trace);
  expect(ticks[28].grenades).toEqual([{ owner: 0, pos: path[88], fuse: 1 }]);
  expect(ticks[29].grenades).toEqual([]);
  const [blast, ...hits] = ticks[29].events;
  expect(blast).toEqual({ kind: "blast", owner: 0, point: path[89] });
  expect(hits).toMatchObject([
    { kind: "blast_hit", owner: 0, victim: 2, killed: false },
  ]);
  const [hit] = hits;
  if (hit.kind !== "blast_hit") throw new Error("not a blast hit");
  expect(hit.damage).toBeGreaterThan(0);
  expect(ticks[29].players[2].health).toBe(100 - hit.damage);
  expect(ticks.flatMap(({ events }) => events)).toHaveLength(2);

  const end = decodeState(second.state);
  expect(end.grenades).toEqual([{ owner: 0, pos: path[89], fuse: -30 }]);
});

test.each(BOT_STYLES)("a %s makes a valid plan", (style) => {
  const state = sim.initialState(3, 0n);
  const botPlan = sim.botPlan(state, 1, style);
  sim.validatePlan(botPlan);
  expect(sim.botPlan(state, 1, style)).toEqual(botPlan);
});

test("bots of different styles plan differently", () => {
  const state = sim.initialState(3, 0n);
  // A camper never walks, a rusher runs.
  const [camper, rusher] = (["camper", "rusher"] as const).map((style) => {
    const plans = [plan(), sim.botPlan(state, 1, style), plan()];
    return decodeState(sim.resolve(state, plans).state).players[1].pose;
  });
  const { x, z } = decodeState(state).players[1].pose;
  expect(camper).toMatchObject({ x, z });
  expect(Math.hypot(rusher.x - x, rusher.z - z)).toBeGreaterThan(1);
});

describe("errors", () => {
  const emptyObject = new TextEncoder().encode("{}");

  test("not_initialised", async () => {
    const fresh = await instantiateSim(wasm);
    expect(() => fresh.initialState(1, 0n)).toThrow(
      expect.objectContaining({ name: "not_initialised", code: 1 }),
    );
  });

  test.each<[string, number, () => unknown]>([
    ["bad_config", 2, () => sim.init(emptyObject, map)],
    ["bad_map", 3, () => sim.init(config, emptyObject)],
    ["bad_state", 4, () => sim.resolve(new Uint8Array(3), [plan()])],
    [
      "bad_plan_encoding",
      5,
      () => sim.resolve(sim.initialState(2, 0n), [plan()]),
    ],
    ["bad_player_count", 6, () => sim.initialState(9, 0n)],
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
      () => sim.preview(sim.initialState(2, 0n), 2, plan(FORWARD)),
    ],
    ["plan_bad_zone", 12, () => sim.zoneReservedTicks(4.5)],
    [
      "plan_over_budget",
      13,
      () => sim.validatePlan(encodePlan(Array(13).fill(WALK), zone(4))),
    ],
    [
      "plan_bad_target",
      14,
      () =>
        sim.validatePlan(
          encodePlan([], { target: { x: Number.NaN, y: 0, z: 0 } }),
        ),
    ],
  ])("%s", (name, code, call) => {
    expect(call).toThrow(expect.objectContaining({ name, code }));
  });
});

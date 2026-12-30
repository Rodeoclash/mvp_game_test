import { beforeEach, describe, expect, test } from "vitest";
import { BOT_STYLES, instantiateSim, type Sim } from "../src/sim";
import {
  decodeState,
  decodeTrace,
  encodePlan,
  IDLE_FRAME,
  type Tick,
  type Zone,
  type ZoneEvent,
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

/** Checks a plan for a lone player who has nothing banked. */
function validate(plan: Uint8Array): void {
  sim.validatePlan(sim.initialState(1, 0n), 0, plan);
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

/** Puts that zone up as the tick `tick` begins. */
function place(radius: number, tick = 0): ZoneEvent {
  return { tick, zone: zone(radius) };
}

const WALK = { ...IDLE_FRAME, forward: 1 };
const THROW = { ...IDLE_FRAME, throws: true };
const NO_TRACE = new Uint8Array();
const IDLE = [0, 0, 0, 0, 0, 0, 0];
const FORWARD = [1, 0, 0, 0, 0, 0, 0];

let sim: Sim;

beforeEach(async () => {
  sim = await instantiateSim(wasm);
  sim.init(config, map);
});

test("reports the ABI version", () => {
  expect(sim.abiVersion()).toBe(16);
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
    // Only resolving moves on to the next slice, in the header, and banks the
    // time that was left, in the two bytes before the flags of the player.
    expect(preview.state.slice(0, 24)).toEqual(state.slice(0, 24));
    expect(preview.state.slice(24, 58)).toEqual(resolved.state.slice(24, 58));
    expect(preview.state.slice(60)).toEqual(resolved.state.slice(60));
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
  expect(() =>
    sim.validatePlan(start, 0, new Uint8Array(32 * 1024 * 1024)),
  ).toThrow();

  expect(start).toEqual(startCopy);
  expect(first).toEqual(firstCopy);
  expect(sim.resolve(start, [plan(FORWARD)])).toEqual(first);
});

test("a zone aims the faster the more of the slice it gets", () => {
  const start = sim.initialState(1, 0n);
  const ticks0 = (radius: number, frames: number) =>
    sim.aimTicks(start, 0, zone(radius), frames);
  const now = (radius: number) =>
    [0, 30, 59].map((frames) => ticks0(radius, frames).now);
  // 14 m away.
  expect(now(0.5)).toEqual([6, 12, 18]);
  expect(now(4)).toEqual([18, 24, 30]);
  const { distance, walking, worst, now: still } = ticks0(4, 30);
  expect(distance).toBeCloseTo(14, 1);
  expect(walking).toBe(still + 3);
  expect(worst).toBeGreaterThan(walking);
  const plans = [encodePlan([], place(4)), plan(), plan()];
  const { trace } = sim.resolve(sim.initialState(3, 1n), plans);
  const ticks = decodeTrace(trace);
  const first = ticks.findIndex(({ events }) => events.length > 0);
  const progress = ticks.map(({ players }) => players[0].aimProgress);
  // The body is a little below the centre of the view, which takes longer.
  expect(first).toBeGreaterThanOrEqual(18);
  expect(first).toBeLessThan(21);
  expect(progress.indexOf(255)).toBe(first);
  for (let i = 1; i <= first; i++) {
    expect(progress[i]).toBeGreaterThan(progress[i - 1]);
  }
  expect(ticks.every(({ players }) => players[1].aimProgress === 0)).toBe(true);
});

test("trails show who moved, up to a death", () => {
  const constants = JSON.parse(new TextDecoder().decode(config));
  constants.bullet_damage = 100;
  sim.init(new TextEncoder().encode(JSON.stringify(constants)), map);
  const start = sim.initialState(4, 1n);
  // Player 1 stands, 2 walks in the first zone, and 3 walks behind a pillar.
  const walk = encodePlan(Array(60).fill(WALK));
  const nudge = encodePlan([WALK]);
  const plans = [encodePlan([], place(2)), nudge, walk, walk];
  const { trace } = sim.resolve(start, plans);
  const ticks = decodeTrace(trace);
  const trails = sim.trails(trace, 0);
  expect(trails.map(({ player, died }) => [player, died])).toEqual([[2, true]]);
  const death = ticks.findIndex(({ players }) => !players[2].alive);
  expect(trails.map(({ path }) => path.length)).toEqual([death + 1]);
  expect(trails.map(({ firstTick }) => firstTick)).toEqual([0]);
  for (const { player, path } of trails) {
    for (const [i, { x, y, z }] of path.entries()) {
      expect(ticks[i].players[player].pose).toMatchObject({ x, y, z });
    }
  }
  expect(sim.trails(trace, 3).map(({ player }) => player)).toEqual([2]);
});

test("a trail comes in pieces if something was in the way", () => {
  // A post halfway between player 0 and player 2, who walks sideways behind it.
  const level = JSON.parse(new TextDecoder().decode(map));
  level.boxes.push({ center: [-17, 1.5, 9], half: [0.4, 1.5, 0.1] });
  sim.init(config, new TextEncoder().encode(JSON.stringify(level)));
  const strafe = encodePlan(Array(60).fill({ ...IDLE_FRAME, strafe: -1 }));
  const start = sim.initialState(3, 1n);
  const { trace } = sim.resolve(start, [plan(), plan(), strafe]);
  const poses = decodeTrace(trace).map(({ players }) => players[2].pose);
  const trails = sim.trails(trace, 0);
  expect(trails).toHaveLength(2);
  const [before, after] = trails;
  expect(before).toMatchObject({ player: 2, died: false, firstTick: 0 });
  expect(after).toMatchObject({ player: 2, died: false });
  expect(after.firstTick).toBeGreaterThan(before.path.length);
  expect(after.firstTick + after.path.length).toBe(60);
  for (const { firstTick, path } of trails) {
    for (const [i, { x, y, z }] of path.entries()) {
      expect(poses[firstTick + i]).toMatchObject({ x, y, z });
    }
  }
});

test("finds the point under the crosshair", () => {
  // Spawn 0 is at (-16, 0, 16), looks north and is 4 m from the west wall.
  const state = sim.initialState(1, 0n);
  const wall = sim.aim(state, 0, { yaw: 9000, pitch: 0 });
  expect(wall.x).toBeCloseTo(-20, 3);
  expect(wall.y).toBeCloseTo(1.6, 3);
  expect(wall.z).toBeCloseTo(16, 3);
  expect(sim.aim(state, 0, { yaw: 0, pitch: -4500 }).z).toBeCloseTo(14.4, 3);
  // The north wall is behind the ramp, whose slope is in the way.
  expect(sim.aim(state, 0).y).toBeCloseTo(1.6, 3);
  // The sky is 30 m away.
  const sky = sim.aim(state, 0, { yaw: 0, pitch: 8900 });
  expect(sky.y).toBeCloseTo(31.6, 1);
  validate(encodePlan([], { tick: 0, zone: { anchor: sky, radius: 1 } }));
});

test("a preview reports when the zone is live", () => {
  const state = sim.initialState(1, 0n);
  const live = sim.preview(state, 0, encodePlan([], place(1)));
  expect(live).toMatchObject({ zoneLive: true });
  expect(sim.preview(state, 0, encodePlan([])).zoneLive).toBe(false);

  // Turning away at 6 degrees a tick, the anchor leaves the view past 45. With the event
  // at the end of the plan, too.
  const turn = { ...IDLE_FRAME, yaw: 600 };
  const isLive = [7, 8].map((ticks) => {
    const plan = encodePlan(Array(ticks).fill(turn), place(1));
    const late = encodePlan(Array(ticks).fill(turn), place(1, ticks));
    const { zoneLive } = sim.preview(state, 0, plan);
    expect(sim.preview(state, 0, late).zoneLive).toBe(zoneLive);
    return zoneLive;
  });
  expect(isLive).toEqual([true, false]);
});

test("a zone goes up at its tick, and stays up until it is dropped", () => {
  const start = sim.initialState(1, 0n);
  const first = sim.resolve(start, [
    encodePlan(Array(10).fill(WALK), place(1, 10)),
  ]);
  const upIn = (trace: Uint8Array) =>
    decodeTrace(trace).map(({ players }) => players[0].isWatching);
  expect(upIn(first.trace)).toEqual([
    ...Array(10).fill(false),
    ...Array(50).fill(true),
  ]);
  const held = decodeState(first.state).players[0].zone;
  expect(held?.radius).toBe(1);
  expect(held?.anchor.y).toBeCloseTo(0.9);
  const walk = Array(40).fill(WALK);
  const second = sim.resolve(first.state, [
    encodePlan(walk, { tick: 20, zone: null }),
  ]);
  expect(upIn(second.trace)).toEqual([
    ...Array(20).fill(true),
    ...Array(40).fill(false),
  ]);
  expect(decodeState(second.state).players[0].zone).toBeNull();
  // Walking keeps it, and is slow.
  const third = sim.resolve(first.state, [encodePlan(walk)]);
  expect(decodeState(third.state).players[0].zone).toEqual(held);
  const [z0, slow, fast] = [first, third, second].map(
    ({ state }) => decodeState(state).players[0].pose.z,
  );
  expect((z0 - fast) / (z0 - slow)).toBeCloseTo(1.5, 1);
});

test("a watching player kills the enemy in its zone", () => {
  const start = sim.initialState(3, 1n);
  const plans = [encodePlan([], place(1)), plan(), plan()];
  const { state, trace } = sim.resolve(start, plans);
  const ticks = decodeTrace(trace);
  const events = (tick: Tick) => tick.events;

  const shots = ticks.flatMap(events).filter(({ kind }) => kind === "shot");
  expect(shots).toHaveLength(6);
  // Not before the zone has been on it for as long as it takes, but it is aimed at from
  // the first one on.
  const { now } = sim.aimTicks(start, 0, zone(1), 0);
  expect(ticks.findIndex(({ events }) => events.length > 0)).toBe(now);
  expect(ticks[0].players[0].aim.pitch).toBeCloseTo(-286, -1);
  expect(ticks[now].events).toMatchObject([
    { kind: "shot", owner: 0, bullet: 0, point: { x: -16, z: 16 } },
  ]);
  expect(ticks[now].bullets).toMatchObject([{ id: 0, owner: 0 }]);
  expect(ticks[now + 1].bullets[0].pos.z).toBeCloseTo(15, 1);

  // 13.6 m to the body at 1 m per tick.
  const hits = ticks.flatMap((tick, index) =>
    tick.events
      .filter((event) => event.kind === "hit")
      .map(({ victim, killed }) => [index, victim, killed]),
  );
  expect(hits).toEqual([
    [now + 14, 2, false],
    [now + 20, 2, false],
    [now + 26, 2, false],
    [now + 32, 2, true],
  ]);
  expect(ticks[now + 31].players[2]).toMatchObject({ health: 25, alive: true });
  expect(ticks[now + 32].players[2]).toMatchObject({ health: 0, alive: false });
  expect(ticks[59].players[0]).toMatchObject({ health: 100, zoneLive: true });

  const end = decodeState(state);
  expect(end.sliceIndex).toBe(1);
  // The last two were fired before it died. One is still on its way to the ramp behind.
  expect(end.bullets.map(({ id }) => id)).toEqual([5]);
  expect(end.players.map(({ frags }) => frags)).toEqual([1, 0, 0]);
  const victim = decodeState(start).players[2];
  expect(end.players[2]).toMatchObject({ health: 100, alive: true });
  expect(end.players[2].pose).not.toEqual(victim.pose);
});

test("bullets in flight are frozen between slices", () => {
  const constants = JSON.parse(new TextDecoder().decode(config));
  constants.player_health = 1000;
  sim.init(new TextEncoder().encode(JSON.stringify(constants)), map);
  const plans = [encodePlan([], place(1)), plan(), plan()];
  const { state, trace } = sim.resolve(sim.initialState(3, 1n), plans);
  const { bullets, players } = decodeState(state);
  expect(bullets.map(({ id }) => id)).toEqual([7, 8]);
  expect(bullets).toMatchObject(decodeTrace(trace)[59].bullets);
  for (const { owner, vel } of bullets) {
    expect(owner).toBe(0);
    expect(Math.hypot(vel.x, vel.y, vel.z)).toBeCloseTo(60, 3);
  }
  // The last shot was on tick 56, and 3 of the 6 ticks after it have passed.
  expect(players[0].cooldown).toBe(3);
});

test("turns and throws take a tick each, and are not idle", () => {
  const start = sim.initialState(1, 0n);
  const turn = { ...IDLE_FRAME, yaw: 600 };
  const plan = encodePlan([turn, turn, IDLE_FRAME, THROW]);
  sim.validatePlan(start, 0, plan);
  const { trace } = sim.preview(start, 0, plan);
  const yaws = decodeTrace(trace).map(({ players }) => players[0].pose.yaw);
  expect(yaws).toEqual([600, 1200, 1200, 1200]);
  expect(sim.burst(start, 0, plan)).toEqual({
    left: 0,
    turnCap: 600,
    banks: 57,
    walkSpeed: 7,
  });
});

test("the trace tells the view of the plan and the aim apart", () => {
  const start = sim.initialState(3, 1n);
  // Player 2 is straight ahead, which is 18 degrees to the left in the end.
  const turns = Array(3).fill({ ...IDLE_FRAME, yaw: -600 });
  const plans = [encodePlan(turns, place(1, 3)), plan(), plan()];
  const ticks = decodeTrace(sim.resolve(start, plans).trace);
  const [shooter, , target] = ticks[5].players;
  expect(shooter.pose).toMatchObject({ yaw: 34_200, pitch: 0 });
  // At the middle of the body, 0.7 m below the eye.
  expect(Math.min(shooter.aim.yaw, 36_000 - shooter.aim.yaw)).toBeLessThan(10);
  expect(shooter.aim.pitch).toBeCloseTo(-286, -1);
  // Who has no target aims along the view.
  const { yaw, pitch } = target.pose;
  expect(target.aim).toEqual({ yaw, pitch });
});

test("a throw flies as foretold, goes off and hurts, and comes back", () => {
  const start = sim.initialState(3, 0n);
  // After 5 ticks, a bit up and towards player 2, 14 m ahead.
  const throwing = encodePlan([
    ...Array(5).fill(IDLE_FRAME),
    { ...THROW, pitch: 600 },
    IDLE_FRAME,
  ]);
  sim.validatePlan(start, 0, throwing);
  const path = sim.grenadePath(start, 0, throwing);
  expect(path).toHaveLength(90);
  expect(sim.grenadePath(start, 0, plan())).toEqual([]);

  const first = sim.resolve(start, [throwing, plan(), plan()]);
  const firstTicks = decodeTrace(first.trace);
  expect(firstTicks.map(({ grenades }) => grenades)).toEqual([
    ...Array(5).fill([]),
    ...path.slice(0, 55).map((pos, i) => [{ owner: 0, pos, fuse: 89 - i }]),
  ]);
  const between = decodeState(first.state);
  expect(between.grenades).toEqual([
    { owner: 0, pos: path[54], fuse: 35, wait: 2 },
  ]);
  expect(between.players).toHaveLength(3);

  const second = sim.resolve(first.state, [plan(), plan(), plan()]);
  const ticks = decodeTrace(second.trace);
  expect(ticks[33].grenades).toEqual([{ owner: 0, pos: path[88], fuse: 1 }]);
  expect(ticks[34].grenades).toEqual([]);
  const [blast, ...hits] = ticks[34].events;
  expect(blast).toEqual({ kind: "blast", owner: 0, point: path[89] });
  expect(hits).toMatchObject([
    { kind: "blast_hit", owner: 0, victim: 2, killed: false },
  ]);
  const [hit] = hits;
  if (hit.kind !== "blast_hit") throw new Error("not a blast hit");
  expect(hit.damage).toBeGreaterThan(0);
  expect(ticks[34].players[2].health).toBe(100 - hit.damage);
  expect(ticks.flatMap(({ events }) => events)).toHaveLength(2);

  const end = decodeState(second.state);
  expect(end.grenades).toEqual([
    { owner: 0, pos: path[89], fuse: -25, wait: 1 },
  ]);
  const third = sim.resolve(second.state, [plan(), plan(), plan()]);
  expect(decodeState(third.state).grenades).toEqual([]);
});

test.each(BOT_STYLES)("a bot of style %s makes a valid plan", (style) => {
  const state = sim.initialState(3, 0n);
  const answer = sim.botPlan(state, NO_TRACE, 1, style);
  sim.validatePlan(state, 1, answer.plan);
  expect(sim.botPlan(state, NO_TRACE, 1, style)).toEqual(answer);
  expect(answer.memory.length).toBeGreaterThan(0);
});

test("a bot goes on from its memory", () => {
  let state = sim.initialState(2, 0n);
  let trace: Uint8Array = NO_TRACE;
  let memory = new Uint8Array();
  for (let slice = 0; slice < 3; slice++) {
    const answer = sim.botPlan(state, trace, 1, "adaptive", memory);
    sim.validatePlan(state, 1, answer.plan);
    expect(answer.memory).not.toEqual(memory);
    memory = answer.memory.slice();
    ({ state, trace } = sim.resolve(state, [plan(), answer.plan]));
  }
  // One that makes no sense counts as none.
  expect(
    sim.botPlan(state, NO_TRACE, 1, "adaptive", new Uint8Array([1, 2])),
  ).toEqual(sim.botPlan(state, NO_TRACE, 1, "adaptive"));
});

test("banked time makes for a burst", () => {
  const start = sim.initialState(1, 0n);
  expect(sim.burst(start, 0, plan())).toEqual({
    left: 0,
    turnCap: 600,
    banks: 60,
    walkSpeed: 7,
  });
  const { state } = sim.resolve(start, [plan(...Array(20).fill(FORWARD))]);
  expect(decodeState(state).players[0].banked).toBe(40);
  const turn = { ...IDLE_FRAME, yaw: 900 };
  const fast = encodePlan([...Array(39).fill(WALK), turn]);
  expect(sim.burst(state, 0, encodePlan([WALK]))).toEqual({
    left: 39,
    turnCap: 900,
    banks: 59,
    walkSpeed: 10.5,
  });
  expect(sim.burst(state, 0, fast)).toEqual({
    left: 0,
    turnCap: 600,
    banks: 20,
    walkSpeed: 7,
  });
  // The same plan is only valid with the time for it.
  sim.validatePlan(state, 0, fast);
  expect(() => validate(fast)).toThrow(
    expect.objectContaining({ name: "plan_turn_rate" }),
  );

  const preview = sim.preview(state, 0, encodePlan(Array(50).fill(WALK)));
  expect(decodeState(preview.state).players[0].banked).toBe(0);
  const ticks = decodeTrace(preview.trace);
  expect(ticks.map(({ players }) => players[0].isBurst)).toEqual([
    ...Array(40).fill(true),
    ...Array(10).fill(false),
  ]);
  const steps = [0, 48].map((tick) => {
    const [from, to] = ticks.slice(tick, tick + 2);
    return from.players[0].pose.z - to.players[0].pose.z;
  });
  expect(steps[0] / steps[1]).toBeCloseTo(1.5, 2);
});

test("bots of different styles plan differently", () => {
  const state = sim.initialState(3, 0n);
  // A camper never walks, a rusher runs.
  const [camper, rusher] = (["camper", "rusher"] as const).map((style) => {
    const plans = [plan(), sim.botPlan(state, NO_TRACE, 1, style).plan, plan()];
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
      () => validate(plan(...Array<number[]>(61).fill(IDLE))),
    ],
    ["plan_bad_move", 8, () => validate(plan([2, 0, 0, 0, 0, 0, 0]))],
    ["plan_bad_flags", 9, () => validate(plan([0, 0, 4, 0, 0, 0, 0]))],
    ["plan_turn_rate", 10, () => validate(plan([0, 0, 0, 0xff, 0x7f, 0, 0]))],
    [
      "bad_player_index",
      11,
      () => sim.preview(sim.initialState(2, 0n), 2, plan(FORWARD)),
    ],
    ["plan_bad_zone", 12, () => validate(encodePlan([], place(4.5)))],
    ["plan_no_time_for_zone", 13, () => validate(encodePlan([], place(4, 60)))],
    ["plan_bad_throw", 14, () => validate(encodePlan([THROW, THROW]))],
    ["bad_trace", 16, () => sim.trails(new Uint8Array(2), 0)],
  ])("%s", (name, code, call) => {
    expect(call).toThrow(expect.objectContaining({ name, code }));
  });
});

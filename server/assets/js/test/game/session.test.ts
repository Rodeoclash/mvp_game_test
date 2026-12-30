import { beforeEach, expect, test } from "vitest";
import { type Controls, IDLE } from "../../src/game/planning";
import { Session } from "../../src/game/session";
import { instantiateSim, type Sim } from "../../src/sim";
import {
  decodeState,
  decodeTrace,
  encodePlan,
  type Frame,
  IDLE_FRAME,
  type Zone,
} from "../../src/wire";
import { readPriv } from "../priv";

const wasm = readPriv("static/sim/sim.wasm");
const config = readPriv("sim_fixtures/config.json");
const map = readPriv("static/maps/arena01.json");

const FORWARD: Controls = { ...IDLE, forward: 1 };
const DOWN_TO_FLOOR = -500;
// A power of two, so that adding up ticks is exact.
const TICK_RATE = 64;
// The second of two players.
const USER = 1;

let sim: Sim;
let start: Uint8Array;
let session: Session;
let committed: Uint8Array[];
let changes: number;

beforeEach(async () => {
  sim = await instantiateSim(wasm);
  sim.init(config, map);
  start = sim.initialState(2, 0n);
  committed = [];
  changes = 0;
  session = new Session(
    sim,
    {
      player: USER,
      tickRate: TICK_RATE,
      playbackSpeed: 0.5,
      zone: { minRadius: 0.5, maxRadius: 4, resizeStep: 0.25 },
      aimEaseSeconds: 0.12,
      showsTrails: true,
    },
    {
      onPlanChange: () => {
        changes += 1;
      },
      onCommit: (plan) => committed.push(plan),
    },
    start,
  );
});

function plan(ticks: number, controls: Controls): void {
  for (let i = 0; i < ticks; i++) session.update(1 / TICK_RATE, () => controls);
}

/** The outcome of the slice from `state`, with the other player idle. */
function resolve(state: Uint8Array, plan: Uint8Array) {
  return sim.resolve(state, [encodePlan([]), plan]);
}

test("a committed plan waits, locked, until the driver plays it", () => {
  session.turn(4500, 0);
  plan(20, FORWARD);
  session.commit();
  session.commit();
  expect(committed).toHaveLength(1);
  expect(session).toMatchObject({ phase: "planning", isLocked: true });
  const { path } = session.slice;

  const { trace, state } = resolve(start, committed[0]);
  session.play(trace, state);
  expect(session.phase).toBe("action");
  expect(session.slice.path.slice(0, path.length)).toEqual(path);
  session.update(1000, () => IDLE);
  expect(session).toMatchObject({ phase: "planning", isLocked: false });
  expect(session.slice.index).toBe(1);
  expect(session.pose).toEqual(decodeState(state).players[USER].pose);
});

test("a locked plan ignores all input until it is unlocked", () => {
  session.turn(0, -1000);
  plan(5, FORWARD);
  // The rest of a flick must not linger behind a commit.
  session.turn(9000, 0);
  expect(session.place()).toBeNull();
  session.commit();
  const { pose, zone, plan: locked } = session;
  const before = changes;
  expect(locked).toEqual(committed[0]);

  session.turn(500, 0);
  plan(5, FORWARD);
  session.resizeZone(2);
  session.takeBack();
  session.rewind();
  expect(session.plan).toEqual(locked);
  expect(session.zone).toEqual(zone);
  expect(session.pose.yaw).toBe(pose.yaw);
  expect(changes).toBe(before);

  session.isLocked = false;
  session.takeBack();
  expect(session.plan).not.toEqual(locked);
  session.commit();
  expect(committed).toHaveLength(2);
});

test("every change of the draft is reported, with the turn on screen", () => {
  let draft = session.plan;
  const expectChange = (act: () => void) => {
    const before = changes;
    act();
    expect(changes).toBeGreaterThan(before);
    expect(session.plan).not.toEqual(draft);
    draft = session.plan;
  };
  expectChange(() => session.turn(300, -300));
  expectChange(() => session.place());
  expectChange(() => session.resizeZone(1));
  expectChange(() => session.takeBack());
  expectChange(() => plan(1, FORWARD));
  session.turn(100, 0);
  draft = session.plan;
  expect(session.toggleThrow()).toBeNull();
  expectChange(() => session.place());
  expectChange(() => session.toggleThrow());
  expectChange(() => session.turn(200, 0));
  session.commit();
  expect(committed).toEqual([draft]);
  session.isLocked = false;
  expectChange(() => session.rewind());
});

test("a snapshot replaces the plan and the slice before it", () => {
  plan(10, FORWARD);
  const first = resolve(start, session.plan);
  session.play(first.trace, first.state);
  const second = resolve(first.state, encodePlan([]));
  session.startFrom(second.state);
  expect(session.phase).toBe("planning");
  expect(session.slice).toMatchObject({ index: 2, kinds: [] });
  expect(session.events).toEqual([]);
  session.replay();
  expect(session.phase).toBe("planning");
});

const WAIT: Controls = { ...IDLE, wait: true };

/** The frames of the plan so far, from its encoding. */
function framesOf(plan: Uint8Array): Frame[] {
  const view = new DataView(plan.buffer, plan.byteOffset);
  const start = [3, 21, 5][plan[2]];
  return Array.from({ length: view.getUint16(0, true) }, (_, i) => {
    const at = start + 7 * i;
    const flags = view.getUint8(at + 2);
    return {
      forward: view.getInt8(at),
      strafe: view.getInt8(at + 1),
      jump: (flags & 1) !== 0,
      throws: (flags & 2) !== 0,
      yaw: view.getInt16(at + 3, true),
      pitch: view.getInt16(at + 5, true),
    };
  });
}

/** The zone that is up in the plan so far. */
function zoneUp() {
  const { zone } = session;
  if (!zone?.aimTicks) throw new Error("no zone");
  const { anchor, radius, aimTicks } = zone;
  return { ...zone, aimTicks, zone: { anchor, radius } satisfies Zone };
}

/** How far the ghost has walked. */
function walked(): number {
  const { path } = session.slice;
  const [first, last] = [path[0], path[path.length - 1]];
  return Math.hypot(last.x - first.x, last.z - first.z);
}

/** Commits, and watches the slice to its end. */
function playOut(from: Uint8Array): Uint8Array {
  session.commit();
  const { trace, state } = resolve(from, committed[committed.length - 1]);
  session.play(trace, state);
  session.update(1000, () => IDLE);
  return state;
}

/** Arms a throw and makes it. */
function throwNow(): void {
  expect(session.toggleThrow()).toBeNull();
  expect(session.place()).toBeNull();
}

test("a turn on the spot spends ticks while the hand moves", () => {
  // 90 degrees in 45 moves, at 6 degrees a tick.
  const used: number[] = [];
  for (let i = 0; i < 45; i++) {
    session.turn(200, 0);
    plan(1, IDLE);
    used.push(session.slice.kinds.length);
  }
  expect(used.slice(0, 9)).toEqual([0, 0, 1, 1, 1, 2, 2, 2, 3]);
  expect(session.slice.kinds).toEqual(Array(15).fill("turning"));
  expect(session.slice.path.at(-1)?.yaw).toBe(9000);
  // It is not idle, so nothing of it is banked.
  expect(session.slice.burst.banks).toBe(45);
  expect(framesOf(session.plan)).toEqual(
    Array(15).fill({ ...IDLE_FRAME, yaw: 600 }),
  );
  sim.validatePlan(start, USER, session.plan);

  // A flick costs the same.
  session.rewind();
  session.turn(9000, 0);
  expect(session.pose.yaw).toBe(600);
  plan(30, IDLE);
  expect(session.slice.kinds).toEqual(Array(15).fill("turning"));
  playOut(start);
  expect(session.pose.yaw).toBe(9000);
});

test("a slice has no time to turn further than its ticks allow", () => {
  session.turn(40 * 600, 0);
  plan(40, IDLE);
  session.turn(-40 * 600, 0);
  plan(100, IDLE);
  expect(session.slice.kinds).toHaveLength(60);
  expect(session.pose.yaw).toBe(20 * 600);
  sim.validatePlan(start, USER, session.plan);
});

/** Where the armed throw goes off. */
function armedEnd() {
  const end = session.armedThrow?.path.at(-1);
  if (!end) throw new Error("no throw is armed");
  return end;
}

test("an armed throw follows the view, up to a tick ahead", () => {
  expect(session.armedThrow).toBeNull();
  const before = changes;
  expect(session.toggleThrow()).toBeNull();
  expect(session.isArmed).toBe(true);
  // Nothing of it is in the plan yet.
  expect(changes).toBe(before);
  expect(session.slice.grenade).toBeNull();
  expect(session.armedThrow?.path).toHaveLength(90);

  const seen = [armedEnd()];
  for (const [yaw, pitch] of [
    [0, 500],
    [0, 1500],
    [300, 0],
  ]) {
    session.turn(yaw, pitch);
    plan(4, IDLE);
    expect(seen).not.toContainEqual(armedEnd());
    seen.push(armedEnd());
  }
  // The simulation says the same about the plan with the throw in it.
  const up = { ...IDLE_FRAME, pitch: 600 };
  const last = { ...IDLE_FRAME, yaw: 300, pitch: 200, throws: true };
  const throwing = encodePlan([up, up, up, last]);
  expect(session.armedThrow?.path).toEqual(
    sim.grenadePath(start, USER, throwing),
  );
});

test("a throw is armed from where the ghost stands", () => {
  session.toggleThrow();
  const first = session.armedThrow?.path[0];
  plan(20, FORWARD);
  const { z } = session.slice.path[20];
  const moved = session.armedThrow?.path[0];
  if (!first || !moved) throw new Error("no throw is armed");
  expect(moved.z - first.z).toBeCloseTo(z - session.slice.path[0].z, 3);
});

test("a click makes the throw at this point of the plan", () => {
  session.turn(0, 1500);
  plan(10, FORWARD);
  session.toggleThrow();
  const armed = session.armedThrow;
  expect(session.place()).toBeNull();
  expect(session.zone).toBeNull();
  expect(session.armedThrow).toBeNull();
  expect(session.slice.grenade).toEqual(armed);
  expect(session.slice.kinds).toEqual([
    ...Array(10).fill("moving"),
    "throwing",
  ]);
  expect(session.slice.burst.banks).toBe(49);

  // Whatever comes after it changes nothing about it.
  session.turn(4500, -1500);
  plan(20, FORWARD);
  expect(session.slice.grenade).toEqual(armed);
  const throwing = framesOf(session.plan).map(({ throws }) => throws);
  expect(throwing.indexOf(true)).toBe(10);
  expect(throwing.lastIndexOf(true)).toBe(10);
  sim.validatePlan(start, USER, session.plan);

  session.commit();
  const { trace, state } = resolve(start, committed[0]);
  const thrown = decodeTrace(trace).map(({ grenades }) => grenades[0]?.pos);
  expect(thrown.slice(0, 10)).toEqual(Array(10).fill(undefined));
  expect(thrown.slice(10)).toEqual(armed?.path.slice(0, 50));
  expect(decodeState(state).grenades[0]).toMatchObject({ fuse: 40, wait: 2 });
});

test("a throw and a zone in one plan, and both taken back", () => {
  session.turn(0, -1000);
  session.toggleThrow();
  const armed = session.armedThrow;
  expect(armed?.path).toHaveLength(90);
  session.resizeZone(1);
  expect(session.nextZone?.radius).toBe(0.75);
  expect(session.armedThrow).toEqual(armed);
  // The click is for the throw now.
  expect(session.place()).toBeNull();
  expect(session.zone).toBeNull();
  expect(session.place()).toBeNull();
  session.resizeZone(3);
  expect(session.zone?.radius).toBe(1.5);
  expect(session.slice.grenade).toEqual(armed);
  sim.validatePlan(start, USER, session.plan);

  expect(session.takeBack()).toBeNull();
  expect(session.zone).toBeNull();
  expect(session.slice.grenade).toEqual(armed);
  expect(session.takeBack()).toBeNull();
  expect(session.slice.grenade).toBeNull();

  // Under a zone, a right click is still for a throw that is only armed.
  session.place();
  expect(session.toggleThrow()).toBeNull();
  session.takeBack();
  expect(session.isArmed).toBe(false);
  expect(session.zone).not.toBeNull();
});

test("the plan goes on under a zone, at half the speed", () => {
  session.turn(0, DOWN_TO_FLOOR);
  plan(20, FORWARD);
  expect(session.slice.burst.walkSpeed).toBeCloseTo(7, 3);
  const { kinds } = session.slice;
  const before = walked();
  // Less than a tick turns, which a zone leaves for the next frame.
  session.turn(300, 0);
  expect(session.place()).toBeNull();
  expect(session.slice.kinds).toBe(kinds);
  expect(kinds).toHaveLength(20);
  expect(session.slice.burst.walkSpeed).toBeCloseTo(3.5, 3);
  const { anchor } = zoneUp();

  plan(20, FORWARD);
  expect(walked() - before).toBeCloseTo((3.5 * 20) / 60, 1);
  // A jump, a turn and a throw go as always.
  session.turn(1200, 0);
  plan(2, IDLE);
  throwNow();
  expect(session.zone).toMatchObject({ anchor, isHeld: false, live: true });
  expect(session.watchedTicks).toEqual({ start: 20, end: 60 });
  expect(session.slice.burst.banks).toBe(0);

  sim.validatePlan(start, USER, session.plan);
  const { path, grenade } = session.slice;
  session.commit();
  const { trace, state } = resolve(start, committed[0]);
  session.play(trace, state);
  expect(session.slice.path.slice(0, path.length)).toEqual(path);
  const thrown = decodeTrace(trace).find(({ grenades }) => grenades.length > 0);
  expect(thrown?.grenades[0].pos).toEqual(grenade?.path[0]);
});

test("a click later in the plan moves the zone there", () => {
  session.turn(0, DOWN_TO_FLOOR);
  session.place();
  const { anchor } = zoneUp();
  plan(20, FORWARD);
  throwNow();
  const slow = walked();
  const { grenade } = session.slice;
  expect(session.place()).toBeNull();
  expect(session.watchedTicks).toEqual({ start: 21, end: 60 });
  expect(zoneUp().anchor).not.toEqual(anchor);
  // The way up to here is walked again without it, and the throw comes along.
  expect(walked()).toBeCloseTo(2 * slow, 1);
  expect(session.slice.kinds).toHaveLength(21);
  expect(session.slice.grenade).not.toEqual(grenade);
  sim.validatePlan(start, USER, session.plan);
  const { path } = session.slice;
  const { trace } = resolve(start, session.plan);
  const poses = decodeTrace(trace).map(({ players }) => players[USER].pose);
  expect(poses.slice(0, 21)).toEqual(path.slice(1));

  session.takeBack();
  expect(session.zone).toBeNull();
  expect(session.watchedTicks).toBeNull();
  expect(session.slice.path).toEqual(path);
});

test("a throw taken back before the zone leaves the zone where it was", () => {
  plan(5, FORWARD);
  throwNow();
  plan(5, FORWARD);
  session.place();
  plan(5, FORWARD);
  const { path } = session.slice;
  session.toggleThrow();
  expect(session.watchedTicks).toEqual({ start: 10, end: 60 });
  expect(session.slice.path.at(-1)?.z).toBeCloseTo(path[16].z, 3);
});

test("the last tick of a slice is the last that a zone can have", () => {
  session.turn(0, DOWN_TO_FLOOR);
  plan(59, FORWARD);
  expect(session.nextZone).not.toBeNull();
  expect(session.place()).toBeNull();
  sim.validatePlan(start, USER, session.plan);
  session.takeBack();
  plan(1, FORWARD);
  expect(session.nextZone).toBeNull();
  expect(session.place()).toBe("no_time_for_zone");
});

test("what a zone would be is told while walking, and is what it gets", () => {
  session.turn(0, DOWN_TO_FLOOR);
  const seen: number[] = [];
  for (let frames = 0; frames < 60; frames += 10) {
    const { nextZone } = session;
    expect(session.place()).toBeNull();
    expect(zoneUp().aimTicks).toEqual(nextZone?.aimTicks);
    session.takeBack();
    seen.push(nextZone?.aimTicks.now ?? 0);
    plan(10, FORWARD);
  }
  // The longer the walk, the less of the slice is left to aim.
  expect(seen).toEqual(seen.toSorted((a, b) => a - b));
  expect(seen[5]).toBeGreaterThan(seen[0] + 5);

  // One that is farther away takes longer, as one would walking.
  session.rewind();
  const far = session.nextZone?.aimTicks;
  session.turn(0, DOWN_TO_FLOOR);
  const near = session.nextZone?.aimTicks;
  if (!far || !near) throw new Error("no zone can be placed");
  expect(far.distance).toBeGreaterThan(near.distance + 5);
  expect(far.now).toBeGreaterThan(near.now);
  expect(far.walking).toBeGreaterThan(far.now);
});

test("a zone holds in the next slices, whatever is done", () => {
  session.turn(0, DOWN_TO_FLOOR);
  plan(30, FORWARD);
  session.place();
  session.resizeZone(2);
  const { zone } = zoneUp();
  const next = playOut(start);
  const held = { ...zone, isHeld: true, live: true, aimed: null };
  expect(session.zone).toMatchObject(held);
  // It has the whole slice, and the plan is still empty.
  expect(zoneUp().aimTicks).toEqual(sim.aimTicks(next, USER, zone, 0));
  expect(session.plan).toEqual(encodePlan([]));
  expect(session.slice.burst.banks).toBe(0);

  plan(5, WAIT);
  plan(20, FORWARD);
  expect(walked()).toBeCloseTo((3.5 * 20) / 60, 1);
  expect(session.zone).toMatchObject(held);
  expect(session.watchedTicks).toEqual({ start: 0, end: 60 });
  expect(session.slice.burst.banks).toBe(0);
  sim.validatePlan(next, USER, session.plan);
  playOut(next);
  expect(session.zone).toMatchObject(held);
});

test("a right click drops the zone of the last slice, and another undoes it", () => {
  session.turn(0, DOWN_TO_FLOOR);
  session.place();
  const { zone } = zoneUp();
  const next = playOut(start);
  plan(10, FORWARD);
  const slow = walked();
  expect(session.takeBack()).toBeNull();
  expect(session.zone).toBeNull();
  expect(session.watchedTicks).toEqual({ start: 0, end: 10 });
  expect(session.slice.burst.banks).toBe(50);
  plan(10, FORWARD);
  expect(walked()).toBeCloseTo(3 * slow, 1);
  sim.validatePlan(next, USER, session.plan);
  const { state } = resolve(next, session.plan);
  expect(decodeState(state).players[USER].zone).toBeNull();

  session.takeBack();
  expect(session.zone).toMatchObject({ ...zone, isHeld: true });
  expect(walked()).toBeCloseTo(2 * slow, 1);
  plan(100, FORWARD);
  expect(session.takeBack()).toBe("no_time_to_drop");
});

test("a held zone is replaced by a new one, and comes back with it", () => {
  session.turn(0, DOWN_TO_FLOOR);
  session.place();
  const { anchor } = zoneUp();
  playOut(start);
  session.turn(400, 0);
  session.resizeZone(4);
  expect(session.zone).toMatchObject({ radius: 0.5, isHeld: true });
  expect(session.nextZone?.radius).toBe(1.5);
  expect(session.place()).toBeNull();
  expect(session.zone).toMatchObject({ radius: 1.5, isHeld: false });
  expect(zoneUp().anchor).not.toEqual(anchor);
  expect(session.watchedTicks).toEqual({ start: 0, end: 60 });
  session.takeBack();
  expect(session.zone).toMatchObject({ anchor, radius: 0.5, isHeld: true });
});

test("in the playback a zone shows only while it is up", () => {
  const watch = () => {
    const seen: (boolean | null)[] = [];
    while (session.phase !== "planning") {
      seen.push(session.zone?.isHeld ?? null);
      // A tick, as the playback has half the speed.
      session.update(2 / TICK_RATE, () => IDLE);
    }
    return seen;
  };
  session.turn(0, DOWN_TO_FLOOR);
  plan(20, FORWARD);
  session.place();
  session.commit();
  const first = resolve(start, committed[0]);
  session.play(first.trace, first.state);
  expect(watch()).toEqual([...Array(20).fill(null), ...Array(40).fill(false)]);

  // Holds while it walks, until another one goes up.
  plan(30, FORWARD);
  session.place();
  session.commit();
  const second = resolve(first.state, committed[1]);
  session.play(second.trace, second.state);
  expect(watch()).toEqual([...Array(30).fill(true), ...Array(30).fill(false)]);

  // Drops that after a while.
  plan(10, WAIT);
  session.takeBack();
  session.commit();
  const third = resolve(second.state, committed[2]);
  session.play(third.trace, third.state);
  expect(watch()).toEqual([...Array(10).fill(true), ...Array(50).fill(null)]);
});

test("a throw that is taken back leaves the turns and its tick if it turned", () => {
  plan(5, FORWARD);
  session.turn(500, 0);
  throwNow();
  plan(5, FORWARD);
  const end = session.slice.path.at(-1);
  session.toggleThrow();
  expect(session.slice.grenade).toBeNull();
  expect(session.slice.path.at(-1)).toEqual(end);
  expect(session.slice.kinds).toEqual([
    ...Array(5).fill("moving"),
    "turning",
    ...Array(5).fill("moving"),
  ]);
  const walk = { ...IDLE_FRAME, forward: 1 };
  expect(framesOf(session.plan)).toEqual([
    ...Array(5).fill(walk),
    { ...IDLE_FRAME, yaw: 500 },
    ...Array(5).fill(walk),
  ]);

  // One without a turn leaves nothing at all, however often.
  session.rewind();
  plan(3, FORWARD);
  for (let i = 0; i < 100; i++) {
    throwNow();
    session.takeBack();
  }
  expect(framesOf(session.plan)).toEqual(Array(3).fill(walk));
  throwNow();
  session.rewind();
  expect(session.slice.grenade).toBeNull();
});

test("a throw that is taken back gives back its share of a burst", () => {
  plan(56, FORWARD);
  const next = playOut(start);
  expect(session.slice.burst.left).toBe(4);
  throwNow();
  plan(5, FORWARD);
  expect(session.slice.bursts).toEqual([true, true, true, true, false, false]);
  session.toggleThrow();
  expect(session.slice.bursts).toEqual([true, true, true, true, false]);
  const { path } = session.slice;
  session.commit();
  const { trace, state } = resolve(next, committed[1]);
  session.play(trace, state);
  expect(session.slice.path.slice(0, path.length)).toEqual(path);
});

test("a throw goes where the view was, on the run and in the air", () => {
  for (const controls of [FORWARD, { ...IDLE, jump: true }]) {
    session.rewind();
    plan(5, controls);
    session.turn(-9000, 400);
    throwNow();
    // It turned as far as any tick can.
    expect(session.slice.path[6].yaw).toBeGreaterThan(36_000 - 601);
    const { grenade } = session.slice;
    plan(4, controls);
    const { path } = session.slice;
    const { trace } = resolve(start, session.plan);
    const ticks = decodeTrace(trace);
    expect(ticks[5].grenades[0].pos).toEqual(grenade?.path[0]);
    expect(
      ticks.slice(0, path.length - 1).map(({ players }) => players[USER].pose),
    ).toEqual(path.slice(1));
  }
});

test("a throw needs a tick", () => {
  session.toggleThrow();
  plan(59, FORWARD);
  expect(session.armedThrow).not.toBeNull();
  plan(1, FORWARD);
  expect(session.armedThrow).toBeNull();
  expect(session.isArmed).toBe(true);
  expect(session.place()).toBe("no_throw_budget");
  session.toggleThrow();
  expect(session.toggleThrow()).toBe("no_throw_budget");
});

test("a throw that is not made is not in the committed plan", () => {
  session.toggleThrow();
  session.commit();
  expect(committed[0]).toEqual(encodePlan([]));
  expect(session.armedThrow).toBeNull();
  session.isLocked = false;
  expect(session.isArmed).toBe(false);
});

test("a grenade is back in the third slice after that of the throw", () => {
  expect(session.grenadeWait).toBe(0);
  throwNow();
  const path = session.slice.grenade?.path ?? [];
  let state = playOut(start);
  expect(session.grenades).toEqual([
    { owner: USER, pos: path[59], fuse: 30, wait: 2 },
  ]);
  expect(session.grenadeWait).toBe(2);
  expect(session.toggleThrow()).toBe("no_grenade");
  state = playOut(state);
  expect(session.grenades).toEqual([]);
  expect(session.grenadeWait).toBe(1);
  expect(session.toggleThrow()).toBe("no_grenade");
  playOut(state);
  expect(session.grenadeWait).toBe(0);
  expect(session.toggleThrow()).toBeNull();
});

test("a blast shows up in the playback", () => {
  throwNow();
  const path = session.slice.grenade?.path ?? [];
  const state = playOut(start);
  session.commit();
  const next = resolve(state, committed[1]);
  session.play(next.trace, next.state);
  // At half speed, so half as many ticks.
  session.update(50 / TICK_RATE, () => IDLE);
  expect(session.playhead).toBe(25);
  expect(session.grenades).toEqual([{ owner: USER, pos: path[84], fuse: 5 }]);
  session.update(12 / TICK_RATE, () => IDLE);
  expect(session.grenades).toEqual([]);
  expect(session.events[0]).toEqual({
    event: { kind: "blast", owner: USER, point: path[89] },
    age: 1,
  });
});

test("the time left idle is a burst in the next slice", () => {
  expect(session.slice.burst).toEqual({
    left: 0,
    turnCap: 600,
    banks: 60,
    walkSpeed: expect.any(Number),
  });
  plan(10, FORWARD);
  plan(5, WAIT);
  expect(session.slice.burst).toEqual({
    left: 0,
    turnCap: 600,
    banks: 50,
    walkSpeed: expect.any(Number),
  });
  expect(session.slice.bursts).toEqual(Array(15).fill(false));

  playOut(start);
  expect(session.slice.burst).toEqual({
    left: 50,
    turnCap: 900,
    banks: 60,
    walkSpeed: expect.any(Number),
  });
  const { z } = session.pose;
  plan(4, WAIT);
  plan(56, FORWARD);
  expect(session.slice.bursts).toEqual([
    ...Array(4).fill(false),
    ...Array(50).fill(true),
    ...Array(6).fill(false),
  ]);
  expect(session.slice.burst).toEqual({
    left: 0,
    turnCap: 600,
    banks: 4,
    walkSpeed: expect.any(Number),
  });
  // 7 m/s, and half of that more in the burst.
  const walked = (7 * (6 + 50 * 1.5)) / 60;
  expect(Math.abs((session.slice.path.at(-1)?.z ?? z) - z)).toBeCloseTo(
    walked,
    1,
  );
});

test("the time of a zone is not banked, nor is the tick of a throw", () => {
  session.turn(0, -600);
  plan(1, IDLE);
  throwNow();
  plan(10, WAIT);
  expect(session.slice.burst.banks).toBe(58);
  session.place();
  // Only the wait before it.
  expect(session.slice.burst.banks).toBe(10);
  session.takeBack();
  expect(session.slice.burst.banks).toBe(58);
});

test("a flick turns faster while the burst lasts", () => {
  plan(54, FORWARD);
  const next = playOut(start);
  expect(session.slice.burst.left).toBe(6);
  session.turn(9000, 0);
  plan(30, IDLE);
  // 6 ticks of 9 degrees and 6 of 6.
  expect(session.slice.kinds).toEqual(Array(12).fill("turning"));
  const yaws = session.slice.path.map(({ yaw }) => yaw);
  expect(yaws.slice(5, 8)).toEqual([4500, 5400, 6000]);
  sim.validatePlan(next, USER, session.plan);
  session.rewind();
  expect(session.slice).toMatchObject({ bursts: [], burst: { left: 6 } });
});

test("the view turns on smoothly as a burst ends", () => {
  plan(58, FORWARD);
  playOut(start);
  expect(session.slice.burst.left).toBe(2);
  session.turn(9000, 0);
  // From here on, the view follows without a pause.
  plan(1, IDLE);
  let last = session.pose.yaw;
  expect(last).toBe(900);
  for (let i = 0; i < 4 * 6; i++) {
    session.update(0.25 / TICK_RATE, () => IDLE);
    const { yaw } = session.pose;
    // A quarter of a tick, at a speed between that of a burst and the usual.
    expect(yaw - last).toBeGreaterThan(140);
    expect(yaw - last).toBeLessThan(230);
    last = yaw;
  }
});

test("playback tells who moves in a burst", () => {
  const state = playOut(start);
  plan(20, FORWARD);
  expect(session.bodies[USER]?.isBurst).toBeUndefined();
  session.commit();
  const { trace, state: next } = resolve(state, committed[1]);
  session.play(trace, next);
  expect(session.bodies.map((body) => body?.isBurst)).toEqual([false, true]);
  // At half speed, tick 20.
  session.update(40 / TICK_RATE, () => IDLE);
  expect(session.bodies[USER]?.isBurst).toBe(false);
});

test("while planning, a zone tells how long one of its size takes to aim", () => {
  session.turn(0, DOWN_TO_FLOOR);
  plan(1, FORWARD);
  const { state } = sim.preview(start, USER, session.plan);
  session.place();
  const seen: number[] = [];
  for (const steps of [0, 4, 100, -2, -100]) {
    session.resizeZone(steps);
    const { zone, aimed, aimTicks } = zoneUp();
    expect(aimed).toBeNull();
    // One tick went to the turn.
    expect(aimTicks).toEqual(sim.aimTicks(state, USER, zone, 1));
    expect(aimTicks.now).toBeLessThan(aimTicks.worst);
    seen.push(aimTicks.now);
  }
  const [smallest, larger, largest, smaller, again] = seen;
  expect(larger).toBeGreaterThan(smallest);
  expect(largest).toBeGreaterThan(larger);
  expect(smaller).toBeLessThan(largest);
  expect(again).toBe(smallest);
});

test("a replay shows the last slice as it was shown", () => {
  session.turn(0, DOWN_TO_FLOOR);
  plan(30, FORWARD);
  throwNow();
  session.place();
  const watch = () => {
    const shown: unknown[] = [];
    while (session.phase !== "planning") {
      const { pose, bodies, tracers, grenades, events, zone, slice } = session;
      const { playhead } = session;
      shown.push(
        structuredClone({ playhead, pose, bodies, tracers, grenades }),
        structuredClone({ events, zone, index: slice.index }),
      );
      session.update(3 / TICK_RATE, () => FORWARD);
    }
    return shown;
  };
  session.commit();
  const { trace, state } = resolve(start, committed[0]);
  session.play(trace, state);
  const first = watch();
  expect(first).toHaveLength(80);

  session.turn(300, 0);
  plan(10, FORWARD);
  const { plan: planned, slice } = session;
  session.replay();
  expect(watch()).toEqual(first);
  expect(session.plan).toEqual(planned);
  expect(session.slice).toBe(slice);
  // Also with the plan locked, and again after it has ended early.
  session.commit();
  session.replay();
  session.update(1, () => IDLE);
  expect(session.endReplay()).toBe(true);
  expect(session.endReplay()).toBe(false);
  expect(session).toMatchObject({ phase: "planning", isLocked: true });
  session.replay();
  expect(watch()).toEqual(first);
});

test("the trail of another player is where it went in the last slice", () => {
  const walk = Array(30).fill({ ...IDLE_FRAME, forward: 1 });
  expect(session.trails).toEqual([]);
  session.commit();
  const { trace, state } = sim.resolve(start, [encodePlan(walk), committed[0]]);
  session.play(trace, state);
  // The playback shows it already.
  expect(session.trails).toEqual([]);
  session.update(1000, () => IDLE);

  expect(session.trails.map(({ player }) => player)).toEqual([0]);
  expect(session.trails).toEqual(sim.trails(trace, USER));

  session.replay();
  expect(session.trails).toEqual([]);
  session.update(1000, () => IDLE);
  expect(session.trails).toHaveLength(1);
  // It tells where somebody went, which a locked plan does not change.
  session.commit();
  expect(session.trails).toHaveLength(1);
  session.toggleTrails();
  expect(session.trails).toEqual([]);
  session.toggleTrails();
  expect(session.trails).toHaveLength(1);

  // Now it stays where it is.
  const next = resolve(state, committed[1]);
  session.play(next.trace, next.state);
  session.update(1000, () => IDLE);
  expect(session.trails).toEqual([]);
});

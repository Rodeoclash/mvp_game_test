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
  isInstant,
} from "../../src/wire";
import { readPriv } from "../priv";

const wasm = readPriv("static/sim/sim.wasm");
const config = readPriv("sim_fixtures/config.json");
const map = readPriv("static/maps/arena01.json");

const FORWARD: Controls = { ...IDLE, forward: 1 };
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
      powerStep: 10,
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
  expect(session.place()).toBeNull();
  // The rest of a flick must not linger behind a commit.
  session.turn(9000, 0);
  session.commit();
  const { pose, zone, plan: locked } = session;
  const before = changes;
  expect(locked).toEqual(committed[0]);

  session.turn(500, 0);
  plan(5, FORWARD);
  session.adjust(2);
  session.removeAction();
  session.rewind();
  expect(session.plan).toEqual(locked);
  expect(session.zone).toEqual(zone);
  expect(session.pose.yaw).toBe(pose.yaw);
  expect(changes).toBe(before);

  session.isLocked = false;
  plan(1, FORWARD);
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
  expectChange(() => session.adjust(1));
  expectChange(() => plan(1, FORWARD));
  expectChange(() => session.removeAction());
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
  const start = plan[2] === 1 ? 19 : 3;
  return Array.from({ length: view.getUint16(0, true) }, (_, i) => {
    const at = start + 8 * i;
    return {
      forward: view.getInt8(at),
      strafe: view.getInt8(at + 1),
      jump: view.getUint8(at + 2) === 1,
      power: view.getUint8(at + 3),
      yaw: view.getInt16(at + 4, true),
      pitch: view.getInt16(at + 6, true),
    };
  });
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

test("looking around while standing takes no time and has no limit", () => {
  session.turn(12_000, 3000);
  // At once, not at the pace of a tick.
  expect(session.pose).toMatchObject({ yaw: 12_000, pitch: 3000 });
  plan(30, IDLE);
  session.turn(12_000, -1000);
  plan(30, IDLE);
  expect(session.slice.kinds).toEqual([]);
  expect(session.slice.burst.banks).toBe(60);
  // One frame, however often the hand moved, the short way round.
  expect(framesOf(session.plan)).toEqual([
    { ...IDLE_FRAME, yaw: -12_000, pitch: 2000 },
  ]);
  sim.validatePlan(start, USER, session.plan);

  playOut(start);
  expect(session.pose).toMatchObject({ yaw: 24_000, pitch: 2000 });
});

test("a turn before a walk is free, and one during it is not", () => {
  session.turn(9000, 0);
  plan(1, FORWARD);
  expect(framesOf(session.plan)).toEqual([
    { ...IDLE_FRAME, yaw: 9000 },
    { ...IDLE_FRAME, forward: 1 },
  ]);
  session.turn(-9000, 0);
  // Ahead of the ghost by what one tick can turn.
  expect(session.pose.yaw).toBe(9000 - 600);
  plan(3, FORWARD);
  expect(session.slice.kinds).toEqual(Array(4).fill("moving"));
  expect(session.slice.path.map(({ yaw }) => yaw)).toEqual([
    0, 9000, 8400, 7800, 7200,
  ]);
  // Whoever stops can finish the turn at once.
  plan(1, IDLE);
  expect(session.pose.yaw).toBe(0);
  expect(session.slice.kinds).toHaveLength(4);
  sim.validatePlan(start, USER, session.plan);
});

test("a turn while waiting leaves the wait idle", () => {
  plan(10, WAIT);
  session.turn(9000, 0);
  plan(10, WAIT);
  expect(session.slice.kinds).toEqual(Array(20).fill("waiting"));
  expect(session.slice.burst.banks).toBe(60);
  const frames = framesOf(session.plan);
  expect(frames).toHaveLength(21);
  expect(frames[10]).toEqual({ ...IDLE_FRAME, yaw: 9000 });
});

test("a turn in the air is limited, and lands where the view was", () => {
  plan(1, { ...IDLE, jump: true });
  session.turn(9000, 0);
  plan(5, IDLE);
  expect(session.slice.path.at(-1)?.yaw).toBe(3000);
  expect(session.slice.kinds).toEqual(Array(6).fill("airborne"));
  // A fall is idle, with or without a turn.
  expect(session.slice.burst.banks).toBe(59);
  const { path } = session.slice;
  session.commit();
  const { trace, state } = resolve(start, committed[0]);
  session.play(trace, state);
  expect(session.slice.path.slice(0, path.length)).toEqual(path);
});

test("a full slice leaves nothing to turn, but one with a zone does", () => {
  plan(60, FORWARD);
  const { yaw } = session.pose;
  session.turn(3000, 0);
  expect(session.pose.yaw).toBe(yaw);

  session.rewind();
  session.turn(0, -1000);
  session.place();
  session.adjust(3);
  const usable = 60 - session.slice.reserved;
  plan(80, FORWARD);
  expect(session.slice.kinds).toHaveLength(usable);
  session.turn(3000, 0);
  expect(session.pose.yaw).toBe(3000);
  expect(session.slice.kinds).toHaveLength(usable);
  sim.validatePlan(start, USER, session.plan);
});

/** Where the armed throw goes off. */
function armedEnd() {
  const end = session.armedThrow?.path.at(-1);
  if (!end) throw new Error("no throw is armed");
  return end;
}

test("an armed throw follows the view and the power", () => {
  expect(session.armedThrow).toBeNull();
  const before = changes;
  expect(session.toggleThrow()).toBeNull();
  expect(session.armedPower).toBe(70);
  // Nothing of it is in the plan yet.
  expect(changes).toBe(before);
  expect(session.slice.grenade).toBeNull();
  expect(session.armedThrow?.path).toHaveLength(90);

  const seen = [armedEnd()];
  for (const change of [
    () => session.turn(0, 2000),
    () => session.turn(3000, 0),
    () => session.adjust(1),
    () => session.adjust(-3),
  ]) {
    change();
    expect(seen).not.toContainEqual(armedEnd());
    seen.push(armedEnd());
  }
  expect(session.armedPower).toBe(50);
  // The simulation says the same about the plan with the throw in it.
  const frame = { ...IDLE_FRAME, yaw: 3000, pitch: 2000, power: 50 };
  const path = sim.grenadePath(start, USER, encodePlan([frame]));
  expect(session.armedThrow?.path).toEqual(path);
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

test("the power stays within its limits and is kept for the next throw", () => {
  session.toggleThrow();
  session.adjust(20);
  expect(session.armedPower).toBe(100);
  session.adjust(-20);
  expect(session.armedPower).toBe(10);
  session.adjust(3);
  session.toggleThrow();
  expect(session.armedPower).toBeNull();
  session.toggleThrow();
  expect(session.armedPower).toBe(40);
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
  expect(session.slice.kinds).toHaveLength(10);

  // Whatever comes after it changes nothing about it.
  session.turn(4500, -1500);
  plan(20, FORWARD);
  expect(session.slice.grenade).toEqual(armed);
  const frames = framesOf(session.plan);
  const index = frames.findIndex(({ power }) => power > 0);
  expect(frames[index].power).toBe(70);
  const ticksBefore = frames.slice(0, index).filter((f) => !isInstant(f));
  expect(ticksBefore).toHaveLength(10);
  sim.validatePlan(start, USER, session.plan);

  session.commit();
  const { trace, state } = resolve(start, committed[0]);
  const thrown = decodeTrace(trace).map(({ grenades }) => grenades[0]?.pos);
  expect(thrown.slice(0, 10)).toEqual(Array(10).fill(undefined));
  expect(thrown.slice(10)).toEqual(armed?.path.slice(0, 50));
  expect(decodeState(state).grenades[0]).toMatchObject({ fuse: 40, wait: 2 });
});

test("a throw and a zone share a slice", () => {
  session.turn(0, -1000);
  expect(session.place()).toBeNull();
  session.toggleThrow();
  // The wheel and the click are for the throw now.
  session.adjust(1);
  expect(session.zone?.radius).toBe(0.5);
  expect(session.place()).toBeNull();
  expect(session.slice.reserved).toBe(0);
  // And for the zone again.
  session.adjust(4);
  expect(session.zone?.radius).toBe(1.5);
  expect(session.slice.reserved).toBe(sim.zoneReservedTicks(1.5));
  expect(session.slice.grenade?.power).toBe(80);
  sim.validatePlan(start, USER, session.plan);

  session.removeAction();
  expect(session.slice.grenade).toBeNull();
  expect(session.zone).not.toBeNull();
  session.removeAction();
  expect(session.zone).toBeNull();
});

test("a throw that is taken back leaves the turns and the time", () => {
  session.turn(3000, 0);
  plan(5, FORWARD);
  plan(1, IDLE);
  session.turn(2000, 0);
  throwNow();
  session.turn(-500, 0);
  const { yaw } = session.pose;
  session.toggleThrow();
  expect(session.slice.grenade).toBeNull();
  expect(session.pose.yaw).toBe(yaw);
  expect(framesOf(session.plan)).toEqual([
    { ...IDLE_FRAME, yaw: 3000 },
    ...Array(5).fill({ ...IDLE_FRAME, forward: 1 }),
    { ...IDLE_FRAME, yaw: 1500 },
  ]);

  // One without a turn leaves nothing at all.
  session.rewind();
  throwNow();
  session.removeAction();
  expect(framesOf(session.plan)).toEqual([]);

  // However often, the plan does not grow.
  for (let i = 0; i < 100; i++) {
    session.turn(100, 0);
    throwNow();
    session.toggleThrow();
  }
  expect(framesOf(session.plan)).toEqual([{ ...IDLE_FRAME, yaw: 10_000 }]);
  throwNow();
  session.rewind();
  expect(session.slice.grenade).toBeNull();
});

test("a throw on the run does not turn faster than the walk", () => {
  plan(5, FORWARD);
  session.turn(9000, 0);
  throwNow();
  plan(1, FORWARD);
  // The throw took all that this tick can turn.
  expect(session.slice.path.at(-1)?.yaw).toBe(600);
  plan(1, FORWARD);
  expect(session.slice.path.at(-1)?.yaw).toBe(1200);
  const { path, grenade } = session.slice;
  session.commit();
  const { trace, state } = resolve(start, committed[0]);
  expect(decodeTrace(trace)[5].grenades[0].pos).toEqual(grenade?.path[0]);
  session.play(trace, state);
  expect(session.slice.path.slice(0, path.length)).toEqual(path);
});

test("a throw in the air goes where the view was", () => {
  plan(3, { ...IDLE, jump: true });
  session.turn(-300, 400);
  throwNow();
  const { grenade } = session.slice;
  session.turn(2000, 0);
  plan(4, IDLE);
  const { path } = session.slice;
  session.commit();
  const { trace, state } = resolve(start, committed[0]);
  expect(decodeTrace(trace)[3].grenades[0].pos).toEqual(grenade?.path[0]);
  session.play(trace, state);
  expect(session.slice.path.slice(0, path.length)).toEqual(path);
});

test("a throw needs a tick to come", () => {
  session.toggleThrow();
  plan(60, FORWARD);
  expect(session.armedThrow).toBeNull();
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
  expect(session.armedPower).toBeNull();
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
    standingTurnCap: null,
    banks: 60,
  });
  plan(10, FORWARD);
  plan(5, WAIT);
  expect(session.slice.burst).toEqual({
    left: 0,
    turnCap: 600,
    standingTurnCap: null,
    banks: 50,
  });
  expect(session.slice.bursts).toEqual(Array(15).fill(false));

  playOut(start);
  expect(session.slice.burst).toEqual({
    left: 50,
    turnCap: 900,
    standingTurnCap: null,
    banks: 60,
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
    standingTurnCap: null,
    banks: 4,
  });
  // 7 m/s, and half of that more in the burst.
  const walked = (7 * (6 + 50 * 1.5)) / 60;
  expect(Math.abs((session.slice.path.at(-1)?.z ?? z) - z)).toBeCloseTo(
    walked,
    1,
  );
});

test("what a zone reserves is not banked, and a throw reserves nothing", () => {
  session.turn(0, -1000);
  session.place();
  session.adjust(7);
  const { reserved } = session.slice;
  expect(reserved).toBeGreaterThan(0);
  expect(session.slice.burst.banks).toBe(60 - reserved);
  throwNow();
  expect(session.slice.burst.banks).toBe(60 - reserved);
});

test("a flick on the run turns faster while the burst lasts", () => {
  plan(54, FORWARD);
  const next = playOut(start);
  expect(session.slice.burst.left).toBe(6);
  plan(1, FORWARD);
  session.turn(9000, 0);
  plan(9, FORWARD);
  // 5 ticks of 9 degrees, then 6 each.
  const yaws = session.slice.path.map(({ yaw }) => yaw);
  expect(yaws.slice(5, 9)).toEqual([3600, 4500, 5100, 5700]);
  sim.validatePlan(next, USER, session.plan);
  session.rewind();
  expect(session.slice).toMatchObject({ bursts: [], burst: { left: 6 } });
});

test("the view turns on smoothly as a burst ends", () => {
  plan(57, FORWARD);
  playOut(start);
  expect(session.slice.burst.left).toBe(3);
  plan(1, FORWARD);
  session.turn(20_000, 0);
  // From here on, the view follows without a pause.
  plan(1, FORWARD);
  let last = session.pose.yaw;
  expect(last).toBe(900);
  for (let i = 0; i < 4 * 6; i++) {
    session.update(0.25 / TICK_RATE, () => FORWARD);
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

import { beforeEach, expect, test } from "vitest";
import { type Controls, IDLE } from "../../src/game/planning";
import { Session } from "../../src/game/session";
import { instantiateSim, type Sim } from "../../src/sim";
import {
  ARMED,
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
  const start = [7, 25, 9][plan[2]];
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
  if (!zone?.arming) throw new Error("no zone");
  const { anchor, radius, arming } = zone;
  return { ...zone, arming, zone: { anchor, radius } satisfies Zone };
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

/** The turn at the end of the plan. */
function endTurnOf(plan: Uint8Array): [number, number] {
  const view = new DataView(plan.buffer, plan.byteOffset);
  return [view.getInt16(3, true), view.getInt16(5, true)];
}

test("turning takes no time, and is in the plan where it was made", () => {
  session.turn(17_000.4, 500);
  plan(10, IDLE);
  expect(session.slice.kinds).toEqual([]);
  expect(session.pose).toMatchObject({ yaw: 17_000.4, pitch: 500 });
  expect(endTurnOf(session.plan)).toEqual([17_000, 500]);
  expect(session.slice.burst.banks).toBe(60);

  // The next frame turns before it walks.
  plan(2, FORWARD);
  session.turn(15_000, -700);
  plan(1, WAIT);
  session.turn(-1000, 0);
  const turned = { ...IDLE_FRAME, forward: 1, yaw: 17_000, pitch: 500 };
  expect(framesOf(session.plan)).toEqual([
    turned,
    { ...IDLE_FRAME, forward: 1 },
    { ...IDLE_FRAME, yaw: 15_000, pitch: -700 },
  ]);
  expect(endTurnOf(session.plan)).toEqual([-1000, 0]);
  expect(session.slice.kinds).toEqual(["moving", "moving", "waiting"]);
  // Waiting with a turn is still waiting.
  expect(session.slice.burst.banks).toBe(58);
  sim.validatePlan(start, USER, session.plan);
  const { yaw, pitch } = session.pose;
  playOut(start);
  expect(session.pose.yaw).toBeCloseTo(yaw, -1);
  expect(session.pose.pitch).toBe(pitch);
});

test("a turn on a full slice shows in the next one", () => {
  plan(60, FORWARD);
  session.turn(5000, 0);
  expect(session.pose.yaw).toBe(5000);
  session.commit();
  const { trace, state } = resolve(start, committed[0]);
  session.play(trace, state);
  // The playback ends with it, so the view does not jump there.
  session.update((2 * 59.99) / TICK_RATE, () => IDLE);
  expect(session.phase).toBe("action");
  expect(Math.abs(session.pose.yaw - 5000)).toBeLessThan(50);
  session.update(1, () => IDLE);
  expect(session.pose.yaw).toBe(5000);
});

test("the playback turns a view evenly that turned in no time", () => {
  session.turn(17_000, 0);
  plan(10, FORWARD);
  session.commit();
  const { trace, state } = resolve(start, committed[0]);
  session.play(trace, state);
  let last = 0;
  // 0.12 s at half speed are 4 ticks.
  for (let i = 0; i < 16; i++) {
    session.update(0.5 / TICK_RATE, () => IDLE);
    const { yaw } = session.pose;
    expect(yaw - last).toBeLessThan(17_000 / 4 / 4 + 1);
    expect(yaw).toBeGreaterThan(last);
    last = yaw;
  }
  expect(last).toBeCloseTo(17_000, 0);
});

/** Where the armed throw goes off. */
function armedEnd() {
  const end = session.armedThrow?.at(-1);
  if (!end) throw new Error("no throw is armed");
  return end;
}

test("an armed throw follows the view", () => {
  expect(session.armedThrow).toBeNull();
  const before = changes;
  expect(session.toggleThrow()).toBeNull();
  expect(session.isArmed).toBe(true);
  // Nothing of it is in the plan yet.
  expect(changes).toBe(before);
  expect(session.slice.grenade).toBeNull();
  expect(session.armedThrow).toHaveLength(90);

  const seen = [armedEnd()];
  for (const [yaw, pitch] of [
    [0, 500],
    [0, 1500],
    [9000, 0],
  ]) {
    session.turn(yaw, pitch);
    plan(4, IDLE);
    expect(seen).not.toContainEqual(armedEnd());
    seen.push(armedEnd());
  }
  // The simulation says the same about the plan with the throw in it.
  const last = { ...IDLE_FRAME, yaw: 9000, pitch: 2000, throws: true };
  const throwing = encodePlan([last]);
  expect(session.armedThrow).toEqual(sim.grenadePath(start, USER, throwing));
});

test("a throw is armed from where the ghost stands", () => {
  session.toggleThrow();
  const first = session.armedThrow?.[0];
  plan(20, FORWARD);
  const { z } = session.slice.path[20];
  const moved = session.armedThrow?.[0];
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
  expect(thrown.slice(10)).toEqual(armed?.slice(0, 50));
  expect(decodeState(state).grenades[0]).toMatchObject({ fuse: 40, wait: 2 });
});

test("a throw and a zone in one plan, and both taken back", () => {
  session.turn(0, -1000);
  session.toggleThrow();
  const armed = session.armedThrow;
  expect(armed).toHaveLength(90);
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
});

/** Everything that a click for the zone must not change on screen. */
function drawn() {
  const { x, y, z, yaw, pitch } = session.pose;
  return [x, y, z, yaw, pitch];
}

function expectDrawn(expected: number[]): void {
  for (const [i, value] of drawn().entries()) {
    // Places are in metres, views in hundredths of a degree.
    const error = Math.abs(value - expected[i]);
    expect(Math.min(error, i === 3 ? 36_000 - error : error)).toBeLessThan(
      i < 3 ? 0.001 : 0.01,
    );
  }
}

const RUN_AND_TURN: [string, () => void][] = [
  ["standing", () => {}],
  ["walking", () => plan(10, FORWARD)],
  ["jumping", () => plan(10, { ...FORWARD, jump: true })],
  [
    "turning in the air",
    () => {
      plan(10, { ...FORWARD, jump: true });
      session.turn(4000, 0);
    },
  ],
  [
    "in the middle of a flick",
    () => {
      plan(4, FORWARD);
      session.turn(9000, 2000);
    },
  ],
  [
    "in the last tick",
    () => {
      plan(59, FORWARD);
      session.turn(500, 0);
    },
  ],
];

test.each(RUN_AND_TURN)("a click for the zone moves nothing, %s", (_, act) => {
  for (const fraction of [0, 0.25, 0.5, 0.9]) {
    session.rewind();
    session.turn(0, DOWN_TO_FLOOR);
    act();
    session.update(fraction / TICK_RATE, () => IDLE);
    const before = drawn();
    const planned = framesOf(session.plan).slice(0, session.slice.kinds.length);

    /** The view stays for good, and the ghost only ends the step it was in. */
    const expectStill = (view: number[]) => {
      expectDrawn(view);
      const { yaw, pitch } = session.pose;
      for (let i = 0; i < 12; i++) {
        session.update(0.25 / TICK_RATE, () => IDLE);
        expect(session.pose.yaw).toBeCloseTo(yaw, 1);
        expect(session.pose.pitch).toBeCloseTo(pitch, 1);
      }
      expect(framesOf(session.plan).slice(0, planned.length)).toEqual(planned);
    };
    expect(session.place()).toBeNull();
    sim.validatePlan(start, USER, session.plan);
    expectStill(before);
    // Looking around, and moving the zone.
    session.turn(-13_000, 700);
    const looking = drawn();
    expect(session.place()).toBeNull();
    sim.validatePlan(start, USER, session.plan);
    expectStill(looking);
    session.resizeZone(1);
    const { length } = session.slice.kinds;
    const still = drawn();
    session.takeBack();
    expectDrawn(still);
    expect(session.slice.kinds).toHaveLength(length);
    sim.validatePlan(start, USER, session.plan);
  }
});

test("a zone ends the plan, but not the turning", () => {
  session.turn(300, DOWN_TO_FLOOR);
  plan(20, FORWARD);
  session.turn(500, 0);
  expect(session.place()).toBeNull();
  expect(session.slice.kinds).toEqual(Array(20).fill("moving"));
  expect(session.slice.event?.tick).toBe(20);
  expect(session.walkRefusal).toBe("plan_ended");
  expect(session.toggleThrow()).toBe("plan_ended");
  const { plan: ended } = session;
  plan(10, { ...FORWARD, jump: true });
  expect(session.plan).toEqual(ended);

  // The character looks where the user does, and the zone stays live behind it.
  const { anchor, armTicks } = zoneUp();
  session.turn(17_000, 0);
  expect(endTurnOf(session.plan)[0]).toBe(17_500);
  expect(session.zone).toMatchObject({ anchor, armTicks, live: true });
  sim.validatePlan(start, USER, session.plan);
  expect(session.place()).toBeNull();
  expect(zoneUp().anchor).not.toEqual(anchor);
  expect(session.slice.event?.tick).toBe(20);

  session.takeBack();
  expect(session.walkRefusal).toBeNull();
  plan(30, IDLE);
  expect(session.slice.kinds).toHaveLength(20);
  expect(session.pose.yaw).toBe(17_800);
});

test("who places a zone in the air still comes down", () => {
  session.turn(0, DOWN_TO_FLOOR);
  plan(10, { ...FORWARD, jump: true });
  expect(session.pose.grounded).toBe(false);
  session.place();
  plan(50, FORWARD);
  expect(session.pose.grounded).toBe(true);
  expect(session.slice.event?.tick).toBeLessThan(session.slice.kinds.length);
  const { path } = session.slice;
  sim.validatePlan(start, USER, session.plan);
  const { trace } = resolve(start, session.plan);
  const poses = decodeTrace(trace).map(({ players }) => players[USER].pose);
  expect(poses.slice(0, path.length - 1)).toEqual(path.slice(1));
});

test("the last tick of a slice is the last that a zone can have", () => {
  session.turn(0, DOWN_TO_FLOOR);
  plan(59, FORWARD);
  expect(session.nextZone).not.toBeNull();
  session.turn(100, 0);
  expect(session.place()).toBeNull();
  expect(session.slice.kinds).toHaveLength(59);
  sim.validatePlan(start, USER, session.plan);
  session.takeBack();
  plan(1, FORWARD);
  expect(session.nextZone).toBeNull();
  expect(session.place()).toBe("no_time_for_zone");
});

test("what a zone would be is told while walking, and is what it gets", () => {
  session.turn(0, DOWN_TO_FLOOR);
  const late: boolean[] = [];
  for (const frames of [0, 20, 40, 58]) {
    plan(frames - session.slice.kinds.length, FORWARD);
    const { nextZone } = session;
    if (!nextZone) throw new Error("no zone can be placed");
    expect(session.place()).toBeNull();
    const { armTicks, armed } = zoneUp();
    expect(armTicks).toBe(nextZone.arming.ticks);
    expect(armed).toBeNull();
    expect(session.armsInTime).toBe(nextZone.isInTime);
    // The slice shows when it fires.
    const { trace } = resolve(start, session.plan);
    const firstArmed = decodeTrace(trace).findIndex(
      ({ players }) => players[USER].armProgress === ARMED,
    );
    const at = session.slice.kinds.length + armTicks;
    expect(firstArmed).toBe(nextZone.isInTime ? at : -1);
    late.push(!nextZone.isInTime);
    session.takeBack();
  }
  expect(late).toEqual([false, false, false, true]);

  // A larger one takes longer. One that is farther away does as well, but the same circle
  // looks smaller there, which can make up for it.
  session.rewind();
  const far = session.nextZone?.arming;
  session.turn(0, DOWN_TO_FLOOR);
  const near = session.nextZone?.arming;
  session.resizeZone(4);
  const large = session.nextZone?.arming;
  if (!far || !near || !large) throw new Error("no zone can be placed");
  expect(far.distance).toBeGreaterThan(near.distance + 5);
  expect(large.ticks).toBeGreaterThan(near.ticks);
});

test("a zone that is placed late is armed in the next slice", () => {
  session.turn(0, DOWN_TO_FLOOR);
  plan(55, FORWARD);
  session.place();
  const { armTicks } = zoneUp();
  expect(session.armsInTime).toBe(false);
  playOut(start);
  expect(session.zone?.armed).toBeCloseTo(5 / armTicks);
  expect(session.armsInTime).toBe(true);
  plan(armTicks - 5, WAIT);
  expect(session.zone?.armed).toBe(1);
  expect(session.slice.zones).toEqual(Array(armTicks - 5).fill("arming"));
  plan(1, WAIT);
  expect(session.slice.zones.at(-1)).toBe("armed");
});

test("a zone holds in the next slice until something is done", () => {
  session.turn(0, DOWN_TO_FLOOR);
  plan(30, FORWARD);
  session.place();
  session.resizeZone(2);
  const { zone } = zoneUp();
  const next = playOut(start);
  const held = { ...zone, isHeld: true, live: true, armed: 1 };
  expect(session.zone).toMatchObject(held);
  expect(session.plan).toEqual(encodePlan([]));
  expect(session.slice.burst.banks).toBe(0);

  // Neither waiting nor turning drops it.
  session.turn(9000, 0);
  plan(5, WAIT);
  expect(session.zone).toMatchObject(held);
  expect(session.dropsZone).toBe(false);
  plan(1, FORWARD);
  expect(session.zone).toBeNull();
  expect(session.dropsZone).toBe(true);
  expect(session.slice.zones).toEqual([...Array(5).fill("armed"), "none"]);
  expect(session.slice.burst.banks).toBe(54);
  sim.validatePlan(next, USER, session.plan);

  session.rewind();
  expect(session.dropsZone).toBe(false);
});

test("a right click drops the zone of the last slice, to bank the time", () => {
  session.turn(0, DOWN_TO_FLOOR);
  session.place();
  const { zone } = zoneUp();
  const next = playOut(start);
  plan(10, WAIT);
  expect(session.takeBack()).toBeNull();
  expect(session.zone).toBeNull();
  // The user knows.
  expect(session.dropsZone).toBe(false);
  expect(session.slice.burst.banks).toBe(50);
  sim.validatePlan(next, USER, session.plan);
  const { state } = resolve(next, session.plan);
  expect(decodeState(state).players[USER]).toMatchObject({
    zone: null,
    banked: 50,
  });

  session.takeBack();
  expect(session.zone).toMatchObject({ ...zone, isHeld: true });
  plan(100, WAIT);
  expect(session.takeBack()).toBe("no_time_to_drop");
});

test("a held zone is quick to aim anew, unless its owner moves", () => {
  session.turn(0, DOWN_TO_FLOOR);
  session.place();
  const { anchor } = zoneUp();
  const next = playOut(start);
  session.turn(400, 0);
  session.resizeZone(4);
  expect(session.zone).toMatchObject({ radius: 0.5, isHeld: true });
  const { nextZone } = session;
  if (!nextZone) throw new Error("no zone can be placed");
  expect(nextZone.radius).toBe(1.5);
  const { ticks, full } = nextZone.arming;
  expect(ticks).toBeLessThan(full);
  expect(session.place()).toBeNull();
  expect(session.zone).toMatchObject({ radius: 1.5, isHeld: false });
  expect(zoneUp().anchor).not.toEqual(anchor);
  expect(zoneUp().arming).toMatchObject({ ticks, full });
  // It is armed when the panel said.
  const { trace } = resolve(next, session.plan);
  const firstArmed = decodeTrace(trace).findIndex(
    ({ players }) => players[USER].armProgress === ARMED,
  );
  expect(firstArmed).toBe(ticks);
  // Moving it again is still about the old one.
  session.turn(-400, 0);
  session.place();
  expect(zoneUp().arming.ticks).toBeLessThanOrEqual(ticks);
  session.takeBack();
  expect(session.zone).toMatchObject({ anchor, radius: 0.5, isHeld: true });

  plan(1, FORWARD);
  const moved = session.nextZone?.arming;
  expect(moved?.ticks).toBe(moved?.full);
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

  // Holds for a while, walks, and places another one.
  plan(10, WAIT);
  plan(20, FORWARD);
  session.place();
  session.commit();
  const second = resolve(first.state, committed[1]);
  session.play(second.trace, second.state);
  expect(watch()).toEqual([
    ...Array(10).fill(true),
    ...Array(20).fill(null),
    ...Array(30).fill(false),
  ]);

  // Drops that after a while.
  plan(10, WAIT);
  session.takeBack();
  session.commit();
  const third = resolve(second.state, committed[2]);
  session.play(third.trace, third.state);
  expect(watch()).toEqual([...Array(10).fill(true), ...Array(50).fill(null)]);
});

test("a throw that is taken back leaves the turns, but not its tick", () => {
  plan(5, FORWARD);
  session.turn(12_000, 300);
  throwNow();
  session.turn(12_000, 0);
  plan(5, FORWARD);
  const { yaw, pitch } = session.pose;
  session.toggleThrow();
  expect(session.slice.grenade).toBeNull();
  expect(session.slice.kinds).toEqual(Array(10).fill("moving"));
  expect(session.slice.path.at(-1)).toMatchObject({ yaw, pitch });
  const walk = { ...IDLE_FRAME, forward: 1 };
  expect(framesOf(session.plan)).toEqual([
    ...Array(5).fill(walk),
    // The short way round.
    { ...walk, yaw: -12_000, pitch: 300 },
    ...Array(4).fill(walk),
  ]);

  // The last one leaves its turn to the end of the plan.
  session.rewind();
  plan(3, FORWARD);
  session.turn(100, 0);
  for (let i = 0; i < 100; i++) {
    throwNow();
    session.takeBack();
  }
  expect(framesOf(session.plan)).toEqual(Array(3).fill(walk));
  expect(endTurnOf(session.plan)).toEqual([100, 0]);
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
    expect(session.slice.path[6].yaw).toBe(27_000);
    const { grenade } = session.slice;
    plan(4, controls);
    const { path } = session.slice;
    const { trace } = resolve(start, session.plan);
    const ticks = decodeTrace(trace);
    expect(ticks[5].grenades[0].pos).toEqual(grenade?.[0]);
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
  const path = session.slice.grenade ?? [];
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
  const path = session.slice.grenade ?? [];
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
    banks: 60,
  });
  plan(10, FORWARD);
  plan(5, WAIT);
  expect(session.slice.burst).toEqual({
    left: 0,
    banks: 50,
  });
  expect(session.slice.bursts).toEqual(Array(15).fill(false));

  playOut(start);
  expect(session.slice.burst).toEqual({
    left: 50,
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
    banks: 4,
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
  throwNow();
  plan(10, WAIT);
  expect(session.slice.burst.banks).toBe(59);
  session.place();
  // Only the wait before it.
  expect(session.slice.burst.banks).toBe(10);
  session.takeBack();
  expect(session.slice.burst.banks).toBe(59);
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

test("while planning, a zone tells how long one of its size takes to arm", () => {
  session.turn(0, DOWN_TO_FLOOR);
  session.place();
  const seen: number[] = [];
  for (const steps of [0, 4, 100, -2, -100]) {
    session.resizeZone(steps);
    const { armTicks, arming } = zoneUp();
    expect(arming.ticks).toBe(armTicks);
    expect(armTicks).toBeLessThan(arming.worst);
    seen.push(armTicks);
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

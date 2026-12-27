import { beforeEach, expect, test } from "vitest";
import { type Controls, IDLE } from "../../src/game/planning";
import { Session } from "../../src/game/session";
import { instantiateSim, type Sim } from "../../src/sim";
import { decodeState, decodeTrace, encodePlan } from "../../src/wire";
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
      grenadeCooldownTicks: 240,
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
  expect(session.placeZone()).toBeNull();
  // The rest of a flick must not linger behind a commit.
  session.turn(9000, 0);
  session.commit();
  const { pose, zone, plan: locked } = session;
  const before = changes;
  expect(locked).toEqual(committed[0]);

  session.turn(500, 0);
  plan(5, FORWARD);
  session.resizeZone(2);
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
  expectChange(() => session.placeZone());
  expectChange(() => session.resizeZone(1));
  expectChange(() => plan(1, FORWARD));
  expectChange(() => session.removeAction());
  expectChange(() => session.toggleThrow());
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

/** Looks at the floor ahead and arms a throw there. */
function armThrow(): void {
  session.turn(0, -1000);
  expect(session.toggleThrow()).toBeNull();
  expect(session.slice.grenade).not.toBeNull();
}

/** Commits, and watches the slice to its end. */
function playOut(from: Uint8Array): Uint8Array {
  session.commit();
  const { trace, state } = resolve(from, committed[committed.length - 1]);
  session.play(trace, state);
  session.update(1000, () => IDLE);
  return state;
}

test("a throw and a zone take each other's place", () => {
  session.turn(0, -1000);
  expect(session.placeZone()).toBeNull();
  expect(session.toggleThrow()).toBeNull();
  expect(session.slice).toMatchObject({
    zone: null,
    reserved: sim.grenadeReservedTicks(),
  });
  const { target } = session.slice.grenade ?? {};
  if (!target) throw new Error("no throw");
  const turn = { forward: 0, strafe: 0, jump: false, yaw: 0, pitch: -600 };
  expect(session.plan).toEqual(encodePlan([turn], { target }));
  expect(session.resizeZone(1)).toBe("no_zone");

  expect(session.placeZone()).toBeNull();
  expect(session.slice).toMatchObject({ grenade: null, reserved: 0 });
  expect(session.zone?.radius).toBe(0.5);

  for (const cancel of [
    () => session.toggleThrow(),
    () => session.removeAction(),
    () => session.rewind(),
  ]) {
    session.rewind();
    armThrow();
    cancel();
    expect(session.slice).toMatchObject({
      zone: null,
      grenade: null,
      reserved: 0,
    });
  }
});

test("a throw leaves less time, and needs enough of it", () => {
  armThrow();
  const usable = 60 - sim.grenadeReservedTicks();
  plan(100, FORWARD);
  expect(session.slice.kinds).toHaveLength(usable);
  sim.validatePlan(session.plan);

  session.toggleThrow();
  plan(1, WAIT);
  expect(session.toggleThrow()).toBe("no_throw_budget");
  expect(session.slice).toMatchObject({ grenade: null, reserved: 0 });
});

test("a throw that does not work out leaves the zone alone", () => {
  session.turn(0, -1000);
  plan(40, WAIT);
  session.placeZone();
  const { zone } = session;
  expect(session.toggleThrow()).toBe("no_throw_budget");
  expect(session.zone).toEqual(zone);

  session.rewind();
  session.turn(0, 6000);
  plan(20, IDLE);
  expect(session.toggleThrow()).toBe("no_target");
});

test("a throw is aimed from where the slice began", () => {
  session.turn(0, -1000);
  plan(2, IDLE);
  session.toggleThrow();
  const { grenade } = session.slice;
  session.toggleThrow();
  plan(20, FORWARD);
  expect(session.toggleThrow()).toBeNull();
  // The same view from elsewhere.
  expect(session.slice.grenade).toEqual(grenade);

  session.commit();
  const { trace } = resolve(start, committed[0]);
  const thrown = decodeTrace(trace).map(({ grenades }) => grenades[0]?.pos);
  expect(thrown).toEqual(grenade?.path.slice(0, 60));
});

test("a thrown grenade is live, goes off, and is back after its cooldown", () => {
  expect(session.grenadeWait).toBe(0);
  armThrow();
  const path = session.slice.grenade?.path ?? [];
  let state = playOut(start);
  expect(session.grenades).toEqual([{ owner: USER, pos: path[59], fuse: 30 }]);
  // The rest of the fuse and 240 ticks of cooldown are 4.5 slices.
  expect(session.grenadeWait).toBe(5);
  expect(session.toggleThrow()).toBe("no_grenade");
  expect(session.slice).toMatchObject({ grenade: null, reserved: 0 });

  for (let wait = 4; wait >= 0; wait--) {
    state = playOut(state);
    expect(session.grenades).toEqual([]);
    expect(session.grenadeWait).toBe(wait);
  }
  expect(session.toggleThrow()).toBeNull();
});

test("a blast shows up in the playback", () => {
  armThrow();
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

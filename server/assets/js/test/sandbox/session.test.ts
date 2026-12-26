import { beforeEach, expect, test } from "vitest";
import type { Controls } from "../../src/sandbox/planning";
import { Session } from "../../src/sandbox/session";
import { instantiateSim, type Sim } from "../../src/sim";
import { readPriv } from "../priv";

const wasm = readPriv("static/sim/sim.wasm");
const config = readPriv("sim_fixtures/config.json");
const map = readPriv("static/maps/arena01.json");

const IDLE: Controls = { forward: 0, strafe: 0, jump: false, wait: false };
const FORWARD: Controls = { ...IDLE, forward: 1 };
const JUMP: Controls = { ...IDLE, jump: true };

// A power of two, so that adding up ticks is exact.
const TICK_RATE = 64;

let sim: Sim;
let session: Session;

beforeEach(async () => {
  sim = await instantiateSim(wasm);
  sim.init(config, map);
  session = new Session(sim, { tickRate: TICK_RATE, playbackSpeed: 0.5 });
});

function plan(ticks: number, controls: Controls): void {
  for (let i = 0; i < ticks; i++) session.update(1 / TICK_RATE, () => controls);
}

function finishPlayback(): void {
  session.update(1000, () => IDLE);
}

test("stands still without input", () => {
  plan(30, IDLE);
  expect(session.slice.kinds).toEqual([]);
  expect(session.slice.path).toHaveLength(1);
});

test("stops at the end of the slice", () => {
  plan(100, FORWARD);
  expect(session.slice.kinds).toHaveLength(60);
  expect(session.pose.z).toBeCloseTo(9, 1);
});

test("a jump runs the clock until the ghost lands", () => {
  plan(1, JUMP);
  plan(59, IDLE);
  const { kinds, path } = session.slice;
  expect(kinds.length).toBeGreaterThan(30);
  expect(kinds.length).toBeLessThan(45);
  expect(new Set(kinds)).toEqual(new Set(["airborne"]));
  expect(path.at(-1)?.grounded).toBe(true);
});

test("a flick plays out at the turn cap", () => {
  session.turn(9000, 0);
  plan(30, IDLE);
  expect(session.slice.kinds).toEqual(Array(15).fill("turning"));
  expect(session.pose.yaw).toBe(9000);
});

test("looking past the pitch limit costs no time", () => {
  session.turn(0, 20_000);
  plan(30, IDLE);
  const used = session.slice.kinds.length;
  expect(session.pose.pitch).toBe(8900);
  expect(used).toBe(15);
  session.turn(0, 500);
  plan(5, IDLE);
  expect(session.slice.kinds).toHaveLength(used);
});

test("the committed slice ends where the ghost stood", () => {
  session.turn(4500, 0);
  plan(20, FORWARD);
  const { path } = session.slice;
  session.commit();
  expect(session.phase).toBe("action");
  expect(session.slice.index).toBe(0);
  expect(session.slice.path).toHaveLength(61);
  expect(session.slice.path.slice(0, 21)).toEqual(path);
  const end = session.slice.path[60];
  expect(end.x).toBeCloseTo(path[20].x, 3);
  expect(end.z).toBeCloseTo(path[20].z, 3);

  finishPlayback();
  expect(session.phase).toBe("planning");
  expect(session.slice.index).toBe(1);
  expect(session.slice.kinds).toEqual([]);
  expect(session.pose).toEqual(end);
});

test("playback runs at the playback speed and ignores input", () => {
  plan(10, FORWARD);
  session.commit();
  session.turn(9000, 0);
  session.update(0.5, () => FORWARD);
  expect(session.playhead).toBe(16);
  finishPlayback();
  plan(1, IDLE);
  expect(session.slice.kinds).toEqual([]);
});

test("a replay keeps the plan", () => {
  session.replay();
  expect(session.phase).toBe("planning");

  plan(10, FORWARD);
  session.commit();
  finishPlayback();
  plan(5, FORWARD);
  const planned = session.slice;
  session.replay();
  expect(session.phase).toBe("replay");
  expect(session.slice.index).toBe(0);
  finishPlayback();
  expect(session.slice).toBe(planned);
  expect(session.slice.kinds).toHaveLength(5);
});

test("rewinding clears the plan and any turn still owed", () => {
  const start = session.pose;
  session.turn(30_000, 0);
  plan(10, FORWARD);
  session.rewind();
  plan(5, IDLE);
  expect(session.slice.kinds).toEqual([]);
  expect(session.pose).toEqual(start);
});

test("a slice that starts in mid-air waits for the first input", () => {
  plan(45, FORWARD);
  plan(1, JUMP);
  plan(14, IDLE);
  session.commit();
  finishPlayback();
  expect(session.pose.grounded).toBe(false);
  plan(10, IDLE);
  expect(session.slice.kinds).toEqual([]);
  plan(1, { ...IDLE, wait: true });
  plan(3, IDLE);
  expect(session.slice.kinds).toEqual(Array(4).fill("airborne"));
});

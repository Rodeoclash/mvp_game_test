import { beforeEach, expect, test } from "vitest";
import { type Controls, IDLE } from "../../src/game/planning";
import {
  SandboxSession as Session,
  type SandboxOptions as SessionOptions,
} from "../../src/sandbox/driver";
import { instantiateSim, type Sim } from "../../src/sim";
import { decodeState, encodePlan, IDLE_FRAME, MAX_PITCH } from "../../src/wire";
import { readPriv } from "../priv";

const wasm = readPriv("static/sim/sim.wasm");
const config = readPriv("sim_fixtures/config.json");
const map = readPriv("static/maps/arena01.json");

const FORWARD: Controls = { ...IDLE, forward: 1 };
const JUMP: Controls = { ...IDLE, jump: true };
const WAIT: Controls = { ...IDLE, wait: true };

// A power of two, so that adding up ticks is exact.
const TICK_RATE = 64;
const OPTIONS: SessionOptions = {
  tickRate: TICK_RATE,
  playbackSpeed: 0.5,
  zone: { minRadius: 0.5, maxRadius: 4, resizeStep: 0.25 },
  aimEaseSeconds: 0.12,
  showsTrails: true,
  dummies: [],
};
// Centidegrees down from the eye at spawn 0 to the body at spawn 2.
const DOWN_TO_BODY = -286;

let sim: Sim;
let session: Session;

beforeEach(async () => {
  sim = await instantiateSim(wasm);
  sim.init(config, map);
  session = new Session(sim, OPTIONS);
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

test("a slow turn costs as much as a flick of the same angle", () => {
  for (let i = 0; i < 45; i++) {
    session.turn(-200, 0);
    plan(2, IDLE);
  }
  expect(session.slice.kinds).toEqual(Array(15).fill("turning"));
  expect(session.slice.path.at(-1)?.yaw).toBe(27_000);
});

test("the view follows the hand before the turn costs anything", () => {
  session.turn(-250, 125.5);
  expect(session.pose).toMatchObject({ yaw: 35_750, pitch: 125.5 });
  plan(10, IDLE);
  expect(session.pose).toMatchObject({ yaw: 35_750, pitch: 125.5 });
  expect(session.slice.kinds).toEqual([]);
});

test("the view does not jump when a slow turn spends a tick", () => {
  let turned = 0;
  for (let i = 0; i < 100; i++) {
    session.turn(50, 0);
    turned += 50;
    session.update(0.25 / TICK_RATE, () => IDLE);
    expect(session.pose.yaw).toBeCloseTo(turned);
  }
  expect(session.slice.kinds).toHaveLength(8);
});

test("the view leads a flick by no more than one tick", () => {
  session.turn(9000, 0);
  expect(session.pose.yaw).toBe(600);
  plan(1, IDLE);
  expect(session.pose.yaw).toBe(600);
  session.update(0.5 / TICK_RATE, () => IDLE);
  expect(session.pose.yaw).toBe(900);
});

test.each([
  ["moving", FORWARD],
  ["waiting", WAIT],
  ["airborne", JUMP],
])("a tick spent %s carries the pending turn for free", (kind, controls) => {
  session.turn(500, 0);
  plan(5, IDLE);
  plan(1, controls);
  expect(session.slice.kinds).toEqual([kind]);
  expect(session.slice.path.at(-1)?.yaw).toBe(500);
  session.turn(599, 0);
  plan(1, controls);
  expect(session.slice.kinds).toHaveLength(2);
  expect(session.slice.path.at(-1)?.yaw).toBe(1099);
});

test("committing spends one tick on the pending turn", () => {
  session.turn(1500, -100);
  plan(10, IDLE);
  expect(session.slice.kinds).toHaveLength(2);
  const { yaw, pitch } = session.pose;
  session.commit();
  expect(session.slice.kinds).toEqual(Array(3).fill("turning"));
  finishPlayback();
  expect(session.pose).toMatchObject({ yaw, pitch });
  plan(5, WAIT);
  expect(session.pose).toMatchObject({ yaw, pitch });
});

test("a full slice ignores the mouse and drops the rest of the turn", () => {
  plan(59, WAIT);
  session.turn(1000, 0);
  expect(session.pose.yaw).toBe(600);
  plan(1, WAIT);
  expect(session.pose.yaw).toBe(600);
  session.turn(300, 300);
  plan(5, IDLE);
  expect(session.pose).toMatchObject({ yaw: 600, pitch: 0 });
  session.commit();
  expect(session.slice.kinds).toHaveLength(60);
  finishPlayback();
  expect(session.pose.yaw).toBe(600);
});

test("a cap beyond what a frame can hold does not overflow it", () => {
  const constants = JSON.parse(new TextDecoder().decode(config));
  constants.turn_rate_deg_per_s = 600 * constants.tick_rate;
  sim.init(new TextEncoder().encode(JSON.stringify(constants)), map);
  session = new Session(sim, OPTIONS);
  session.turn(35_000, 0);
  plan(1, IDLE);
  expect(session.slice.path.at(-1)?.yaw).toBe(32_767);
  plan(5, IDLE);
  expect(session.slice.kinds).toHaveLength(1);
  expect(session.pose.yaw).toBe(35_000);
});

test("looking past the pitch limit costs no time", () => {
  session.turn(0, 20_000);
  plan(30, IDLE);
  expect(session.pose.pitch).toBe(8900);
  expect(session.slice.kinds).toHaveLength(14);
  session.turn(0, 5000);
  plan(5, IDLE);
  expect(session.pose.pitch).toBe(8900);
  expect(session.slice.kinds).toHaveLength(14);
  // Looking back down starts at the limit, not at where the hand went.
  session.turn(0, -100);
  expect(session.pose.pitch).toBe(8800);
});

test.each([1, -1])("the simulation has the same pitch limit, %i", (sign) => {
  const plan = encodePlan(Array(16).fill({ ...IDLE_FRAME, pitch: sign * 600 }));
  const { state } = sim.preview(sim.initialState(1, 0n), 0, plan);
  expect(decodeState(state).players[0].pose.pitch).toBe(sign * MAX_PITCH);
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
  session.turn(400, 0);
  const planned = session.slice;
  session.replay();
  expect(session.phase).toBe("replay");
  expect(session.slice.index).toBe(0);
  finishPlayback();
  expect(session.slice).toBe(planned);
  expect(session.slice.kinds).toHaveLength(5);
  expect(session.pose.yaw).toBe(400);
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

/** Aims at the body of dummy 2, straight ahead, and zones it. */
function watchDummy(): void {
  session = new Session(sim, { ...OPTIONS, dummies: ["still", "still"] });
  session.turn(0, DOWN_TO_BODY);
  expect(session.place()).toBeNull();
}

test("a new zone is the smallest, is live and takes no time", () => {
  watchDummy();
  // The ramp behind the dummy.
  expect(session.zone?.anchor.z).toBeCloseTo(-5.4, 0);
  expect(session.zone).toMatchObject({ radius: 0.5, live: true });
  expect(session.slice.reserved).toBe(0);
  expect(session.slice.kinds).toEqual([]);
});

test("there is no zone on the sky", () => {
  session.turn(0, 6000);
  plan(20, IDLE);
  expect(session.place()).toBe("no_surface");
  expect(session.zone).toBeNull();
  expect(session.resizeZone(1)).toBe("no_zone");
});

test("a zone takes the time that the simulation says from the plan", () => {
  watchDummy();
  expect(session.resizeZone(6)).toBeNull();
  const reserved = sim.zoneReservedTicks(2);
  expect(reserved).toBeGreaterThan(0);
  expect(session.slice.reserved).toBe(reserved);
  plan(100, FORWARD);
  expect(session.slice.kinds).toHaveLength(60 - reserved);
  session.turn(500, 0);
  expect(session.pose.yaw).toBe(0);
  session.commit();
  expect(session.phase).toBe("action");
});

test("a zone cannot grow into time that is spent, but can shrink", () => {
  watchDummy();
  session.resizeZone(6);
  plan(30, FORWARD);
  const { zone } = session;
  expect(session.resizeZone(8)).toBe("no_budget");
  expect(session.zone).toEqual(zone);
  expect(session.resizeZone(-2)).toBeNull();
  expect(session.zone?.radius).toBe(1.5);
  session.removeAction();
  expect(session.zone).toBeNull();
  plan(100, FORWARD);
  expect(session.slice.kinds).toHaveLength(60);
});

test("a zone leaves room for the turn that is on screen", () => {
  watchDummy();
  plan(12, WAIT);
  session.turn(100, 0);
  // The largest zone leaves 12 ticks, and the turn needs a 13th.
  expect(session.resizeZone(100)).toBe("no_budget");
  expect(session.resizeZone(13)).toBeNull();
  session.commit();
  expect(session.slice.kinds).toHaveLength(13);
});

test("a zone is only live while its anchor is in view", () => {
  watchDummy();
  session.turn(4400, 0);
  plan(20, IDLE);
  expect(session.zone?.live).toBe(true);
  session.turn(200, 0);
  expect(session.zone?.live).toBe(false);
  session.turn(-200, 0);
  expect(session.zone?.live).toBe(true);
});

test("rewinding removes the zone but not the one of the last slice", () => {
  watchDummy();
  session.resizeZone(4);
  const { zone } = session;
  session.commit();
  finishPlayback();

  session.place();
  session.resizeZone(8);
  plan(10, FORWARD);
  session.rewind();
  expect(session.zone).toBeNull();
  expect(session.slice).toMatchObject({ kinds: [], reserved: 0 });
  expect(session.reuseZone()).toBeNull();
  expect(session.zone).toEqual(zone);
  session.rewind();
  plan(100, FORWARD);
  expect(session.slice.kinds).toHaveLength(60);
});

test("the zone of the last slice can be used again if it is visible", () => {
  watchDummy();
  expect(session.reuseZone()).toBe("no_previous");
  session.resizeZone(4);
  const { zone } = session;
  session.commit();
  finishPlayback();
  expect(session.zone).toBeNull();

  session.turn(9000, 0);
  plan(20, IDLE);
  expect(session.reuseZone()).toBe("not_visible");
  session.rewind();
  plan(50, WAIT);
  expect(session.reuseZone()).toBe("no_budget");
  expect(session.zone).toBeNull();
  session.rewind();
  expect(session.reuseZone()).toBeNull();
  expect(session.zone).toEqual(zone);
});

test("a zoned dummy is shot, dies and respawns", () => {
  watchDummy();
  const spawn = session.bodies[2]?.pose;
  session.commit();
  expect(session.bodies[2]?.health).toBe(100);
  expect(session.zone?.live).toBe(true);
  // 24 ticks in: 6 to aim, one hit, and later bullets still on their way.
  session.update(48 / TICK_RATE, () => IDLE);
  expect(session.bodies[2]).toMatchObject({ health: 75, alive: true });
  expect(session.tracers.length).toBeGreaterThan(0);
  expect(session.slice.start.players[0].frags).toBe(0);
  session.update(40 / TICK_RATE, () => IDLE);
  expect(session.bodies[2]).toMatchObject({ health: 0, alive: false });

  finishPlayback();
  expect(session.slice.start.players[0].frags).toBe(1);
  expect(session.bodies[2]).toMatchObject({ health: 100, alive: true });
  expect(session.bodies[2]?.pose).not.toEqual(spawn);
  const kills = session.events.filter(
    ({ event }) => event.kind === "hit" && event.killed,
  );
  expect(kills).toHaveLength(1);
});

test("in playback the view turns onto the target and back", () => {
  // Dummy 2 is 14 m ahead, well off the middle of the view.
  watchDummy();
  session.turn(2000, 0);
  plan(5, IDLE);
  session.commit();
  finishPlayback();
  session.replay();
  const { path } = session.slice;
  const planned = path[path.length - 1];
  expect(planned).toMatchObject({ yaw: 2000, pitch: DOWN_TO_BODY });

  /** Goes on to `tick`, and returns the view there. */
  const viewAt = (tick: number) => {
    const ticks = tick - (session.playhead ?? 0);
    session.update((2 * ticks) / TICK_RATE, () => IDLE);
    return session.pose;
  };
  expect(viewAt(0)).toEqual(path[0]);
  // The barrel is on it before the first shot, and the meter fills up to that.
  const aimed: number[] = [];
  for (const tick of [1, 2, 3, 4, 5]) {
    viewAt(tick);
    aimed.push(session.zone?.aimed ?? 0);
  }
  expect(aimed).toEqual(aimed.toSorted((a, b) => a - b));
  expect(aimed[0]).toBeGreaterThan(0);
  const onTarget = viewAt(6);
  expect(session.zone?.live).toBe(true);
  expect(session.zone?.aimed).toBeGreaterThan(aimed[4]);
  expect(session.zone?.aimed).toBeLessThan(1);
  expect(session.events).toEqual([]);
  // Less than a degree of the turn is left.
  expect(Math.abs(onTarget.yaw)).toBeLessThan(100);
  expect(Math.abs(onTarget.pitch - DOWN_TO_BODY)).toBeLessThan(20);
  expect(session.bodies[0]?.pose).toEqual(onTarget);
  // Where the user stands and what was planned is not touched.
  expect(onTarget).toMatchObject({ x: planned.x, z: planned.z });
  expect(session.slice.path[6].yaw).toBe(2000);
  expect(Math.abs(viewAt(17).yaw)).toBeLessThan(10);
  expect(session.zone).toMatchObject({ live: true, aimed: 1 });
  expect(session.events[0].event).toMatchObject({ kind: "shot", owner: 0 });
  // The dummy is dead by now, and there is nothing to aim at.
  expect(viewAt(55)).toMatchObject({ yaw: 2000, pitch: DOWN_TO_BODY });
  expect(session.zone).toMatchObject({ live: true, aimed: 0 });

  finishPlayback();
  expect(session.pose).toEqual(planned);
});

test("while planning, dummies are frozen and show where they were going", () => {
  session = new Session(sim, { ...OPTIONS, dummies: ["strafe"] });
  const { pose } = session.slice.start.players[1];
  expect(session.velocities?.[1]).toEqual({ x: 0, y: 0, z: 0 });
  plan(10, FORWARD);
  expect(session.bodies[1]?.pose).toEqual(pose);
  session.commit();
  expect(session.velocities).toBeNull();
  finishPlayback();
  expect(session.bodies[1]?.pose.x).toBeCloseTo(pose.x - 7, 0);
  // The test's clock runs at 64 ticks per second, the simulation at 60.
  expect(session.velocities?.[1].x).toBeCloseTo((-7 * TICK_RATE) / 60, 1);
});

test("a grenade in front of a dummy hurts it in the next slice", () => {
  session = new Session(sim, { ...OPTIONS, dummies: ["still", "still"] });
  // Lands a few metres short of dummy 2, 14 m ahead, and rolls on.
  session.turn(0, 1000);
  plan(5, IDLE);
  expect(session.toggleThrow()).toBeNull();
  expect(session.place()).toBeNull();
  session.commit();
  finishPlayback();
  expect(session.events).toEqual([]);
  expect(session.bodies[2]?.health).toBe(100);

  session.commit();
  finishPlayback();
  const [blast, hit, ...rest] = session.events.map(({ event }) => event);
  expect(blast).toMatchObject({ kind: "blast", owner: 0 });
  expect(hit).toMatchObject({ kind: "blast_hit", owner: 0, victim: 2 });
  expect(rest).toEqual([]);
  if (hit.kind !== "blast_hit") throw new Error("not a blast hit");
  expect(session.bodies[2]?.health).toBe(100 - hit.damage);
});

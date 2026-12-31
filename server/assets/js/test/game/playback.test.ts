import { describe, expect, test } from "vitest";
import {
  armedAt,
  type Bodies,
  bodiesAt,
  easeViews,
  eventsUntil,
  finalVelocities,
  grenadesAt,
  interpolate,
  metresFlown,
  poseAt,
  shotAge,
  tracersAt,
} from "../../src/game/playback";
import { feedLines } from "../../src/sandbox/dummies";
import type { Pose, Tick, TraceEvent } from "../../src/wire";

function pose(x: number, yaw = 0, pitch = 0): Pose {
  return { x, y: 0, z: -x, yaw, pitch, grounded: true };
}

test("interpolates between the two ticks around a position", () => {
  const poses = [pose(0), pose(1, 100, -50), pose(3, 200, -100)];
  expect(poseAt(poses, 0)).toMatchObject({ x: 0 });
  expect(poseAt(poses, 1.5)).toMatchObject({
    x: 2,
    z: -2,
    yaw: 150,
    pitch: -75,
  });
});

test("stays on the last tick at and past the end", () => {
  const poses = [pose(0), pose(1)];
  expect(poseAt(poses, 1)).toEqual(poses[1]);
  expect(poseAt(poses, 7.5)).toEqual(poses[1]);
});

test("turns the short way across north", () => {
  expect(interpolate(pose(0, 35_900), pose(0, 300), 0.5).yaw).toBe(100);
  expect(interpolate(pose(0, 100), pose(0, 35_700), 0.5).yaw).toBe(35_900);
});

const at = (x: number) => ({ x, y: 1, z: 0 });

function tick(bullets: [number, number][], events: TraceEvent[] = []): Tick {
  return {
    players: [
      {
        pose: pose(0),
        aim: { yaw: 0, pitch: 0 },
        armProgress: 0,
        health: 100,
        alive: true,
        isWatching: false,
        zoneLive: false,
        isBurst: false,
      },
    ],
    bullets: bullets.map(([id, x]) => ({ id, owner: 0, pos: at(x) })),
    grenades: [],
    events,
  };
}

test("bullets fly on from tick to tick, by id", () => {
  const ticks = [
    tick([
      [7, 1],
      [8, 5],
      [9, 9],
    ]),
    // 7 hits something, 8 flies on, 9 leaves the level and 10 is fired.
    tick(
      [
        [8, 6],
        [10, 0],
      ],
      [{ kind: "impact", bullet: 7, owner: 0, point: at(1.5) }],
    ),
  ];
  const snapshots = [tick([]), ...ticks];
  expect(tracersAt(snapshots, ticks, 0.5)).toEqual([]);
  expect(tracersAt(snapshots, ticks, 1.5)).toEqual([
    {
      owner: 0,
      pos: at(1.25),
      heading: { x: 0.5, y: 0, z: 0 },
      flown: Infinity,
    },
    {
      owner: 0,
      pos: at(5.5),
      heading: { x: 1, y: 0, z: 0 },
      flown: Infinity,
    },
  ]);
});

test("grenades fly on until their blast, by owner", () => {
  const grenade = (owner: number, x: number, fuse: number) => ({
    owner,
    pos: at(x),
    fuse,
  });
  const ticks: Tick[] = [
    // Player 2 throws one.
    { ...tick([]), grenades: [grenade(0, 1, 1), grenade(2, 5, 9)] },
    {
      ...tick([], [{ kind: "blast", owner: 0, point: at(2) }]),
      grenades: [grenade(2, 6, 8)],
    },
    { ...tick([]), grenades: [grenade(2, 7, 7)] },
  ];
  // That of player 1 has gone off, and is only cooling down.
  const start = {
    ...tick([]),
    grenades: [grenade(0, 0, 2), grenade(1, 3, 0)],
  };
  const snapshots = [start, ...ticks];
  expect(grenadesAt(snapshots, ticks, 0.5)).toEqual([grenade(0, 0.5, 1.5)]);
  expect(grenadesAt(snapshots, ticks, 1.5)).toEqual([
    grenade(0, 1.5, 0.5),
    grenade(2, 5.5, 8.5),
  ]);
  expect(grenadesAt(snapshots, ticks, 2)).toEqual([grenade(2, 6, 8)]);
});

test("the feed tells what a blast did", () => {
  const hurt = (victim: number, killed: boolean) => ({
    event: {
      kind: "blast_hit" as const,
      owner: 0,
      point: at(0),
      victim,
      damage: 43,
      killed,
    },
    age: 0,
  });
  expect(feedLines([hurt(2, false), hurt(3, true), hurt(0, false)])).toEqual([
    "hit dummy 2 with a grenade for 43",
    "killed dummy 3 with a grenade",
    "hit yourself with a grenade for 43",
  ]);
});

test("events show up at the end of their tick, and age", () => {
  const hit = (victim: number, killed: boolean): TraceEvent => ({
    kind: "hit",
    bullet: 1,
    owner: 0,
    point: at(0),
    victim,
    killed,
  });
  const shot: TraceEvent = {
    kind: "shot",
    bullet: 2,
    owner: 0,
    point: at(0),
    direction: at(0),
  };
  const ticks = [tick([], [shot, hit(2, false)]), tick([], [hit(2, true)])];
  expect(eventsUntil(ticks, 0.9)).toEqual([]);
  expect(eventsUntil(ticks, 1.5)).toEqual([
    { event: shot, age: 0.5 },
    { event: hit(2, false), age: 0.5 },
  ]);
  expect(feedLines(eventsUntil(ticks, 2))).toEqual([
    "hit dummy 2",
    "killed dummy 2",
  ]);
});

test("bodies move between ticks but lose health at the end of one", () => {
  const body = { pose: pose(0), health: 100, alive: true };
  const dead = { pose: pose(2), health: 0, alive: false };
  const snapshots = [
    { players: [body], bullets: [], grenades: [] },
    { players: [dead], bullets: [], grenades: [] },
    { players: [dead], bullets: [], grenades: [] },
  ];
  expect(bodiesAt(snapshots, 0.5)).toEqual([{ ...body, pose: pose(1) }]);
  expect(bodiesAt(snapshots, 1)).toEqual([dead]);
});

test("the last tick shows how fast the living were moving", () => {
  const players = (x: number) => [
    { pose: pose(x), health: 100, alive: true },
    { pose: pose(x), health: 0, alive: false },
  ];
  const snapshots = [0, 5, 5.5].map((x) => ({
    players: players(x),
    bullets: [],
    grenades: [],
  }));
  expect(finalVelocities(snapshots, 10)).toEqual([
    { x: 5, y: 0, z: -5 },
    { x: 0, y: 0, z: 0 },
  ]);
});

test("the age of the latest shot of a player", () => {
  const shot = (owner: number): TraceEvent => ({
    kind: "shot",
    bullet: 1,
    owner,
    point: at(0),
    direction: at(1),
  });
  const ticks = [tick([], [shot(0)]), tick([], [shot(0), shot(1)]), tick([])];
  expect(shotAge(eventsUntil(ticks, 0.5), 0)).toBeNull();
  expect(shotAge(eventsUntil(ticks, 1.5), 0)).toBe(0.5);
  expect(shotAge(eventsUntil(ticks, 2.5), 0)).toBe(0.5);
  expect(shotAge(eventsUntil(ticks, 1.5), 1)).toBeNull();
});

test("a bullet is as far from the muzzle as it has flown", () => {
  const shot: TraceEvent = {
    kind: "shot",
    bullet: 7,
    owner: 0,
    point: at(1),
    direction: at(1),
  };
  const ticks = [tick([[7, 1]], [shot]), tick([[7, 5]])];
  const [tracer] = tracersAt([tick([]), ...ticks], ticks, 1.5);
  expect(tracer.flown).toBe(2);
  expect(metresFlown(ticks, 7, at(9))).toBe(8);
  expect(metresFlown(ticks, 8, at(9))).toBe(Number.POSITIVE_INFINITY);
});

describe("easeViews", () => {
  const TICKS = 20;
  const EASE = 4;

  /** The views, for someone who looks to `yaw` and aims at `aims` by tick. */
  function views(yaw: number, aims: Record<number, number>): number[] {
    const ticks = Array.from({ length: TICKS }, (_, index) => {
      const base = tick([]);
      const aim = { yaw: aims[index] ?? yaw, pitch: 0 };
      return {
        ...base,
        players: [{ ...base.players[0], pose: pose(index, yaw), aim }],
      };
    });
    const bodies = [{ pose: pose(0, yaw), health: 100, alive: true }];
    const eased = easeViews(ticks, EASE, bodies, bodies);
    // Nobody moves for it.
    expect(eased.map(({ players }) => players[0].pose.x)).toEqual([
      ...ticks.keys(),
    ]);
    return eased.map(({ players }) => players[0].pose.yaw);
  }

  test("turns evenly onto a target, and back", () => {
    const aims = Object.fromEntries([8, 9, 10, 11, 12].map((t) => [t, 1400]));
    expect(views(1000, aims)).toEqual([
      ...Array(8).fill(1000),
      1100,
      1200,
      1300,
      1400,
      1400,
      1300,
      1200,
      1100,
      ...Array(4).fill(1000),
    ]);
  });

  test("a planned turn takes as long, and ends in time", () => {
    const from = [{ pose: pose(0, 35_900), health: 100, alive: true }];
    const to = [{ pose: pose(0, 300), health: 100, alive: true }];
    const ticks = Array.from({ length: 6 }, () => {
      const base = tick([]);
      const aim = { yaw: 35_900, pitch: 0 };
      return { ...base, players: [{ ...base.players[0], aim }] };
    });
    const yaws = (after: Bodies) =>
      easeViews(ticks, EASE, from, after).map(
        ({ players }) => players[0].pose.yaw,
      );
    // One that comes after the last tick.
    expect(yaws(to)).toEqual([35_900, 35_900, 0, 100, 200, 300]);
    // Somebody who is dead by then starts somewhere else.
    ticks[5].players[0].alive = false;
    expect(yaws(to)).toEqual(Array(6).fill(35_900));
  });

  test("never jumps, and ends on the planned view", () => {
    // A target from the first tick to the last, and another in between.
    const aims = Object.fromEntries(
      Array.from({ length: TICKS }, (_, index) => [
        index,
        index < 10 ? 35_800 : 600,
      ]),
    );
    const seen = views(200, aims);
    expect(seen[EASE - 1]).toBe(35_800);
    expect(seen[10 + EASE - 1]).toBe(600);
    expect(seen[TICKS - 1]).toBe(200);
    let last = 200;
    for (const yaw of seen) {
      // The larger of the two turns, over four ticks, the short way round.
      const step = ((yaw - last + 54_000) % 36_000) - 18_000;
      expect(Math.abs(step)).toBeLessThanOrEqual(200);
      last = yaw;
    }
  });
});

test("the meter fills evenly until the zone is armed, and stays full", () => {
  const ticks = [0, 85, 170, 255, 255, 0, 51].map((armProgress) => {
    const base = tick([]);
    return { ...base, players: [{ ...base.players[0], armProgress }] };
  });
  const armed = (tick: number) => armedAt(ticks, 0, tick);
  expect([0, 0.9, 1].map(armed)).toEqual([0, 0, 0]);
  expect(armed(1.5)).toBeCloseTo(0.5 / 3);
  expect(armed(2)).toBeCloseTo(1 / 3);
  expect(armed(3.5)).toBeCloseTo(2.5 / 3);
  expect([4, 4.5, 4.99].map(armed)).toEqual([1, 1, 1]);
  // It is dropped, and another one placed.
  expect([5, 5.5].map(armed)).toEqual([0, 0]);
  expect(armed(6.5)).toBeCloseTo(0.1);
  // In the first tick, what was before is not known.
  expect(armedAt(ticks.slice(1), 0, 0.5)).toBeCloseTo(1 / 3);
});

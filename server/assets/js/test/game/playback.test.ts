import { expect, test } from "vitest";
import {
  bodiesAt,
  eventsUntil,
  finalVelocities,
  interpolate,
  poseAt,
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
    players: [{ pose: pose(0), health: 100, alive: true, zoneLive: false }],
    bullets: bullets.map(([id, x]) => ({ id, owner: 0, pos: at(x) })),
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
    { owner: 0, pos: at(1.25), heading: { x: 0.5, y: 0, z: 0 } },
    { owner: 0, pos: at(5.5), heading: { x: 1, y: 0, z: 0 } },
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
    { players: [body], bullets: [] },
    { players: [dead], bullets: [] },
    { players: [dead], bullets: [] },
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
  }));
  expect(finalVelocities(snapshots, 10)).toEqual([
    { x: 5, y: 0, z: -5 },
    { x: 0, y: 0, z: 0 },
  ]);
});

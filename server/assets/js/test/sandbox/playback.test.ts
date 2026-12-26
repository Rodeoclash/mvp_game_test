import { expect, test } from "vitest";
import { interpolate, poseAt } from "../../src/sandbox/playback";
import type { Pose } from "../../src/wire";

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

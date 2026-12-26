import type { Pose } from "../wire";

const FULL_TURN = 36_000;
const HALF_TURN = FULL_TURN / 2;

/** The pose a fraction `t` of the way between two ticks. */
export function interpolate(from: Pose, to: Pose, t: number): Pose {
  // The yaw wraps, so take the short way round.
  const yawDelta =
    ((to.yaw - from.yaw + FULL_TURN + HALF_TURN) % FULL_TURN) - HALF_TURN;
  return {
    x: from.x + (to.x - from.x) * t,
    y: from.y + (to.y - from.y) * t,
    z: from.z + (to.z - from.z) * t,
    yaw: (from.yaw + yawDelta * t + FULL_TURN) % FULL_TURN,
    pitch: from.pitch + (to.pitch - from.pitch) * t,
    grounded: to.grounded,
  };
}

/** The pose at a fractional tick, where `poses[n]` is the pose at tick `n`. */
export function poseAt(poses: readonly Pose[], tick: number): Pose {
  const last = poses.length - 1;
  const index = Math.min(Math.floor(tick), last);
  const from = poses[index];
  return index === last
    ? from
    : interpolate(from, poses[index + 1], tick - index);
}

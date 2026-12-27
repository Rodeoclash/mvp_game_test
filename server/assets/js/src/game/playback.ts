import type {
  Bullet,
  Grenade,
  Pose,
  Tick,
  TraceEvent,
  TracePlayer,
  Vec3,
} from "../wire";

const FULL_TURN = 36_000;
const HALF_TURN = FULL_TURN / 2;

/** A player as far as others can see it. */
export type Body = Pick<TracePlayer, "pose" | "health" | "alive"> & {
  /** Whether it moves in a burst right now. Unknown while the world is frozen. */
  isBurst?: boolean;
};

/**
 * Players by index. Those that the user knows nothing about are missing. The
 * user itself never is.
 */
export type Bodies = readonly (Body | undefined)[];

/** The world at one instant: the state a slice starts from, or a tick. */
export interface Snapshot {
  players: Bodies;
  bullets: readonly Bullet[];
  /** Those that have gone off can still be listed. */
  grenades: readonly Grenade[];
}

/** A bullet to draw. `heading` is where it flies, at no particular length. */
export interface Tracer {
  owner: number;
  pos: Vec3;
  heading: Vec3;
}

/** An event with the ticks that have passed since. */
export interface PastEvent {
  event: TraceEvent;
  age: number;
}

/** The turn from one yaw to another, the short way round. */
export function yawBetween(from: number, to: number): number {
  return ((to - from + FULL_TURN + HALF_TURN) % FULL_TURN) - HALF_TURN;
}

/** Brings any yaw into the range from 0 up to a full turn. */
export function wrapYaw(yaw: number): number {
  return ((yaw % FULL_TURN) + FULL_TURN) % FULL_TURN;
}

/** The pose a fraction `t` of the way between two ticks. */
export function interpolate(from: Pose, to: Pose, t: number): Pose {
  return {
    ...mix(from, to, t),
    yaw: wrapYaw(from.yaw + yawBetween(from.yaw, to.yaw) * t),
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

/**
 * Every player at a fractional tick before the last snapshot, where
 * `snapshots[n]` is the world at tick `n`.
 */
export function bodiesAt(snapshots: readonly Snapshot[], tick: number): Bodies {
  const index = Math.floor(tick);
  const next = snapshots[index + 1].players;
  return snapshots[index].players.map((body, player) => {
    const to = next[player];
    if (!body || !to) return body;
    const { pose, health, alive } = body;
    return {
      pose: interpolate(pose, to.pose, tick - index),
      health,
      alive,
      // What the coming tick says is about the way to it.
      isBurst: to.isBurst,
    };
  });
}

/**
 * The bullets in flight at a fractional tick before the end. `ticks[n]` leads
 * from `snapshots[n]` to `snapshots[n + 1]`.
 */
export function tracersAt(
  snapshots: readonly Snapshot[],
  ticks: readonly Tick[],
  tick: number,
): Tracer[] {
  const index = Math.floor(tick);
  const { bullets, events } = ticks[index];
  return snapshots[index].bullets.flatMap(({ id, owner, pos }) => {
    const next =
      bullets.find((bullet) => bullet.id === id)?.pos ??
      events.find((event) => "bullet" in event && event.bullet === id)?.point;
    // One that leaves the level is just gone.
    if (!next) return [];
    return [
      { owner, pos: mix(pos, next, tick - index), heading: sub(next, pos) },
    ];
  });
}

/** The grenades among `grenades` that are still to go off. */
export function liveGrenades(grenades: readonly Grenade[]): Grenade[] {
  return grenades.filter(({ fuse }) => fuse > 0);
}

/**
 * The grenades that are still to go off at a fractional tick before the end.
 * `ticks[n]` leads from `snapshots[n]` to `snapshots[n + 1]`. One that is thrown
 * shows up at the end of its first tick.
 */
export function grenadesAt(
  snapshots: readonly Snapshot[],
  ticks: readonly Tick[],
  tick: number,
): Grenade[] {
  const index = Math.floor(tick);
  const passed = tick - index;
  const { grenades, events } = ticks[index];
  return liveGrenades(snapshots[index].grenades).flatMap(
    ({ owner, pos, fuse }) => {
      const next =
        grenades.find((grenade) => grenade.owner === owner)?.pos ??
        events.find((event) => event.kind === "blast" && event.owner === owner)
          ?.point;
      if (!next) return [];
      return [{ owner, pos: mix(pos, next, passed), fuse: fuse - passed }];
    },
  );
}

/** Everything that has happened by a fractional tick, oldest first. */
export function eventsUntil(ticks: readonly Tick[], tick: number): PastEvent[] {
  return ticks
    .slice(0, Math.floor(tick))
    .flatMap(({ events }, index) =>
      events.map((event) => ({ event, age: tick - (index + 1) })),
    );
}

/** The ticks since the latest shot of `player` among `events`, if there is one. */
export function shotAge(
  events: readonly PastEvent[],
  player: number,
): number | null {
  const shot = events.findLast(
    ({ event }) => event.kind === "shot" && event.owner === player,
  );
  return shot?.age ?? null;
}

/** What to add to the words for a hit that was not one of a bullet. */
export function weaponNote(event: TraceEvent): string {
  if (event.kind !== "blast_hit") return "";
  // The damage can be more than there was health left.
  const damage = event.killed ? "" : ` for ${event.damage}`;
  return ` with a grenade${damage}`;
}

/**
 * Metres per second of every player in the last tick. The dead are at rest, and
 * so is who was not there for the whole tick.
 */
export function finalVelocities(
  snapshots: readonly Snapshot[],
  tickRate: number,
): Vec3[] {
  const [before, after] = snapshots.slice(-2);
  return after.players.map((body, player) => {
    const from = before.players[player];
    if (!body?.alive || !from) return { x: 0, y: 0, z: 0 };
    const { x, y, z } = sub(body.pose, from.pose);
    return { x: x * tickRate, y: y * tickRate, z: z * tickRate };
  });
}

function mix(from: Vec3, to: Vec3, t: number): Vec3 {
  return {
    x: from.x + (to.x - from.x) * t,
    y: from.y + (to.y - from.y) * t,
    z: from.z + (to.z - from.z) * t,
  };
}

function sub(a: Vec3, b: Vec3): Vec3 {
  return { x: a.x - b.x, y: a.y - b.y, z: a.z - b.z };
}

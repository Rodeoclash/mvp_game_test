import {
  ARMED,
  type Bullet,
  type Grenade,
  type Pose,
  type Tick,
  type TraceEvent,
  type TracePlayer,
  type Turn,
  type Vec3,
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
  /** Metres from the muzzle, or `Infinity` if the shot is too long ago to know. */
  flown: number;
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
    const now = mix(pos, next, tick - index);
    const flown = metresFlown(ticks.slice(0, index), id, now);
    return [{ owner, pos: now, heading: sub(next, pos), flown }];
  });
}

/** Metres from the shot of a bullet among `ticks` to `pos`. */
export function metresFlown(
  ticks: readonly Tick[],
  bullet: number,
  pos: Vec3,
): number {
  // Few bullets fly for long.
  for (let index = ticks.length - 1; index >= 0; index--) {
    for (const event of ticks[index].events) {
      if (event.kind !== "shot" || event.bullet !== bullet) continue;
      const { x, y, z } = sub(pos, event.point);
      return Math.hypot(x, y, z);
    }
  }
  return Number.POSITIVE_INFINITY;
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

/**
 * The same ticks with everyone looking where they aim, which is along the planned view
 * without a target. The rules let a view turn in no time. Here it takes `easeTicks`, so
 * that one can follow it. It begins with the views of `start` and ends with those of
 * `end`, the states before and after the slice.
 */
export function easeViews(
  ticks: readonly Tick[],
  easeTicks: number,
  start: Bodies,
  end: Bodies,
): Tick[] {
  const span = Math.max(1, Math.round(easeTicks));
  const views = start.map((body, player) => {
    const wanted = ticks.flatMap(({ players }) => players[player]?.aim ?? []);
    // Somebody can be missing from the trace.
    if (!body || wanted.length < ticks.length) return null;
    // Who has died starts the next slice somewhere else.
    const last = ticks.at(-1)?.players[player]?.alive
      ? end[player]?.pose
      : null;
    return easedViews(body.pose, wanted, last ?? null, span);
  });
  return ticks.map((tick, index) => ({
    ...tick,
    players: tick.players.map((body, player) => {
      const view = views[player]?.[index];
      return view ? { ...body, pose: { ...body.pose, ...view } } : body;
    }),
  }));
}

function easedViews(
  start: Turn,
  wanted: readonly Turn[],
  end: Turn | null,
  span: number,
): Turn[] {
  // Without a jump at north.
  let yaw = start.yaw;
  const track = [...wanted, ...(end ? [end] : [])].map((view) => {
    yaw += yawBetween(wrapYaw(yaw), view.yaw);
    return { yaw, pitch: view.pitch };
  });
  // The mean of the latest ticks turns a jump into an even turn.
  const views = wanted.map((_, index) => {
    const mean = { yaw: 0, pitch: 0 };
    for (let i = index - span + 1; i <= index; i++) {
      const view = track[i] ?? start;
      mean.yaw += view.yaw / span;
      mean.pitch += view.pitch / span;
    }
    return mean;
  });
  const last = views.at(-1);
  const goal = end && track.at(-1);
  if (last && goal) {
    // What is still missing at the end is made up for in the last ticks.
    const missing = {
      yaw: goal.yaw - last.yaw,
      pitch: goal.pitch - last.pitch,
    };
    const first = Math.max(0, views.length - span);
    const steps = views.length - first;
    for (let i = first; i < views.length; i++) {
      const share = (i - first + 1) / steps;
      views[i].yaw += missing.yaw * share;
      views[i].pitch += missing.pitch * share;
    }
  }
  return views.map(({ yaw, pitch }) => ({ yaw: wrapYaw(yaw), pitch }));
}

/**
 * How far the zone of `player` is armed at a fractional tick before the end, from 0 to 1.
 * It gets to 1 at the end of the first tick in which it can fire.
 */
export function armedAt(
  ticks: readonly Tick[],
  player: number,
  tick: number,
): number {
  const index = Math.floor(tick);
  const to = ticks[index].players[player].armProgress;
  const from = ticks[index - 1]?.players[player].armProgress ?? to;
  // A new zone starts again at once.
  const progress = to > from ? from + (to - from) * (tick - index) : to;
  return progress / ARMED;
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

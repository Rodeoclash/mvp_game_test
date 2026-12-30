import type { Frame, Turn } from "../wire";

/** The keys that act on one tick. */
export interface Controls {
  forward: number;
  strafe: number;
  jump: boolean;
  wait: boolean;
}

export const IDLE: Readonly<Controls> = {
  forward: 0,
  strafe: 0,
  jump: false,
  wait: false,
};

/** What a tick of the slice was spent on. */
export type TickKind =
  | "moving"
  | "turning"
  | "waiting"
  | "airborne"
  | "throwing";

export type SegmentKind = TickKind | "unspent";

/** From the tick `start` up to but not including `end`. */
export interface TickRange {
  start: number;
  end: number;
}

/** A run of ticks of the same kind. */
export interface Segment {
  kind: SegmentKind;
  ticks: number;
  /** Whether a zone is up. */
  isWatched: boolean;
  /** Whether these are burst ticks. Unspent ones would be if they were used. */
  isBurst: boolean;
}

/** What a slice is spent on. */
export interface Spending {
  /** What each tick so far went to. */
  kinds: readonly TickKind[];
  /** Whether each tick so far was a burst tick. */
  bursts: readonly boolean[];
  /** Burst ticks that are left. */
  burstLeft: number;
  /** When a zone is up. */
  watched: TickRange | null;
}

/** Shortens `turn` to at most `cap`, in the same direction. */
export function clampTurn(turn: Turn, cap: number): Turn {
  const length = Math.hypot(turn.yaw, turn.pitch);
  if (length <= cap) return turn;
  // Multiplies first, so that a turn along one axis reaches the cap exactly.
  return {
    yaw: (turn.yaw * cap) / length,
    pitch: (turn.pitch * cap) / length,
  };
}

/**
 * Splits `pending` into the whole centidegrees that one tick can turn, at most
 * `cap` long, and the rest.
 */
export function takeTurn(pending: Turn, cap: number): [Turn, Turn] {
  const { yaw, pitch } = clampTurn(pending, cap);
  const turn = { yaw: Math.trunc(yaw), pitch: Math.trunc(pitch) };
  const rest = {
    yaw: pending.yaw - turn.yaw,
    pitch: pending.pitch - turn.pitch,
  };
  return [turn, rest];
}

/** Whether the keys alone make the clock run. */
export function spendsTime(controls: Controls): boolean {
  const { forward, strafe, jump, wait } = controls;
  return forward !== 0 || strafe !== 0 || jump || wait;
}

/**
 * What the tick of `frame` went to. Turning comes free with anything else that a frame
 * does, so it only counts when there is nothing else. `grounded` is whether the player
 * stood on the ground before the tick.
 */
export function frameKind(frame: Frame, grounded: boolean): TickKind {
  if (frame.throws) return "throwing";
  if (frame.forward !== 0 || frame.strafe !== 0) return "moving";
  if (frame.jump || !grounded) return "airborne";
  return frame.yaw !== 0 || frame.pitch !== 0 ? "turning" : "waiting";
}

/** The radius of a zone after `steps` turns of the wheel, within its limits. */
export function resizeRadius(
  radius: number,
  steps: number,
  limits: { minRadius: number; maxRadius: number; resizeStep: number },
): number {
  const { minRadius, maxRadius, resizeStep } = limits;
  const resized = radius + steps * resizeStep;
  return Math.max(minRadius, Math.min(maxRadius, resized));
}

/** The timeline of a slice of `ticksPerSlice` ticks, in order. */
export function buildTimeline(
  { kinds, bursts, burstLeft, watched }: Spending,
  ticksPerSlice: number,
): Segment[] {
  const segments: Segment[] = [];
  const burstEnd = kinds.length + burstLeft;
  for (let tick = 0; tick < ticksPerSlice; tick++) {
    const kind = kinds[tick] ?? "unspent";
    const isBurst = bursts[tick] ?? tick < burstEnd;
    const isWatched =
      watched !== null && tick >= watched.start && tick < watched.end;
    const last = segments.at(-1);
    if (
      last?.kind === kind &&
      last.isBurst === isBurst &&
      last.isWatched === isWatched
    ) {
      last.ticks += 1;
    } else segments.push({ kind, ticks: 1, isWatched, isBurst });
  }
  return segments;
}

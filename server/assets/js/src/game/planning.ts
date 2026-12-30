import type { Turn } from "../wire";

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

export type SegmentKind = TickKind | "unspent" | "zone";

/** A run of ticks of the same kind. */
export interface Segment {
  kind: SegmentKind;
  ticks: number;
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
  /** Whether a zone gets the rest of the slice. */
  hasZone: boolean;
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
 * What a tick without a throw went to. Turning comes free with anything else that
 * runs the clock, so it only counts when nothing else does. `grounded` is whether
 * the player stood on the ground before the tick.
 */
export function tickKind(controls: Controls, grounded: boolean): TickKind {
  if (controls.forward !== 0 || controls.strafe !== 0) return "moving";
  if (controls.jump || !grounded) return "airborne";
  return controls.wait ? "waiting" : "turning";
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
  { kinds, bursts, burstLeft, hasZone }: Spending,
  ticksPerSlice: number,
): Segment[] {
  const segments: Segment[] = [];
  const add = (kind: SegmentKind, ticks: number, isBurst: boolean) => {
    const last = segments.at(-1);
    if (last?.kind === kind && last.isBurst === isBurst) last.ticks += ticks;
    else if (ticks > 0) segments.push({ kind, ticks, isBurst });
  };
  for (const [tick, kind] of kinds.entries()) add(kind, 1, bursts[tick]);
  const rest = ticksPerSlice - kinds.length;
  if (hasZone) {
    add("zone", rest, false);
    return segments;
  }
  const burst = Math.min(burstLeft, rest);
  add("unspent", burst, true);
  add("unspent", rest - burst, false);
  return segments;
}

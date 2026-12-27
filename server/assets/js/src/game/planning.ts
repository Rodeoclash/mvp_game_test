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
export type TickKind = "moving" | "turning" | "waiting" | "airborne";

export type SegmentKind = TickKind | "unspent" | "reserved";

/** A run of ticks of the same kind. */
export interface Segment {
  kind: SegmentKind;
  ticks: number;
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
 * What a spent tick went to. Turning is free while something else runs the
 * clock, so it only counts when nothing else does. `grounded` is whether the
 * player stood on the ground before the tick.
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

/**
 * The timeline of a slice of `ticksPerSlice` ticks, in order. The last
 * `reserved` of them belong to the zone or the throw.
 */
export function buildTimeline(
  kinds: readonly TickKind[],
  reserved: number,
  ticksPerSlice: number,
): Segment[] {
  const segments: Segment[] = [];
  for (const kind of kinds) {
    const last = segments.at(-1);
    if (last?.kind === kind) last.ticks += 1;
    else segments.push({ kind, ticks: 1 });
  }
  const unspent = ticksPerSlice - reserved - kinds.length;
  if (unspent > 0) segments.push({ kind: "unspent", ticks: unspent });
  if (reserved > 0) segments.push({ kind: "reserved", ticks: reserved });
  return segments;
}

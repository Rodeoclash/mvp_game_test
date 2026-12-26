import { type Frame, MAX_FRAME_TURN } from "../wire";

/** The keys that act on one tick. */
export interface Controls {
  forward: number;
  strafe: number;
  jump: boolean;
  wait: boolean;
}

/** A change of view in centidegrees. Positive is left and up. */
export interface Turn {
  yaw: number;
  pitch: number;
}

/** What a tick of the slice was spent on. */
export type TickKind = "moving" | "turning" | "waiting" | "airborne";

export type SegmentKind = TickKind | "unspent";

/** A run of ticks of the same kind. */
export interface Segment {
  kind: SegmentKind;
  ticks: number;
}

/**
 * Splits `pending` into the whole centidegrees that one tick can turn, at most
 * `cap` long, and the rest.
 */
export function takeTurn(pending: Turn, cap: number): [Turn, Turn] {
  const limit = Math.min(cap, MAX_FRAME_TURN);
  const length = Math.hypot(pending.yaw, pending.pitch);
  const [scale, divisor] = length > limit ? [limit, length] : [1, 1];
  // Multiplies first, so that a turn along one axis reaches the cap exactly.
  const turn = {
    yaw: Math.trunc((pending.yaw * scale) / divisor),
    pitch: Math.trunc((pending.pitch * scale) / divisor),
  };
  const rest = {
    yaw: pending.yaw - turn.yaw,
    pitch: pending.pitch - turn.pitch,
  };
  return [turn, rest];
}

/**
 * The input frame for the next tick, or `null` if nothing in it spends time.
 * `falling` means that the clock runs even without input.
 */
export function buildFrame(
  controls: Controls,
  turn: Turn,
  falling: boolean,
): Frame | null {
  const { forward, strafe, jump, wait } = controls;
  const active =
    forward !== 0 ||
    strafe !== 0 ||
    turn.yaw !== 0 ||
    turn.pitch !== 0 ||
    jump ||
    wait ||
    falling;
  return active
    ? { forward, strafe, jump, yaw: turn.yaw, pitch: turn.pitch }
    : null;
}

/** `grounded` is whether the player stood on the ground before the tick. */
export function tickKind(frame: Frame, grounded: boolean): TickKind {
  if (frame.forward !== 0 || frame.strafe !== 0) return "moving";
  if (frame.yaw !== 0 || frame.pitch !== 0) return "turning";
  return frame.jump || !grounded ? "airborne" : "waiting";
}

/** The timeline of a slice of `ticksPerSlice` ticks, in order. */
export function buildTimeline(
  kinds: readonly TickKind[],
  ticksPerSlice: number,
): Segment[] {
  const segments: Segment[] = [];
  for (const kind of kinds) {
    const last = segments.at(-1);
    if (last?.kind === kind) last.ticks += 1;
    else segments.push({ kind, ticks: 1 });
  }
  const unspent = ticksPerSlice - kinds.length;
  if (unspent > 0) segments.push({ kind: "unspent", ticks: unspent });
  return segments;
}

import { type Frame, isInstant, MAX_POWER, type Turn } from "../wire";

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
export type TickKind = "moving" | "waiting" | "airborne";

export type SegmentKind = TickKind | "unspent" | "reserved";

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
  /** Ticks at the end that belong to the zone. */
  reserved: number;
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

/** Whether the keys walk or jump. */
export function isMove({ forward, strafe, jump }: Controls): boolean {
  return forward !== 0 || strafe !== 0 || jump;
}

/**
 * What a spent tick went to. `grounded` is whether the player stood on the
 * ground before the tick.
 */
export function tickKind(controls: Controls, grounded: boolean): TickKind {
  if (controls.forward !== 0 || controls.strafe !== 0) return "moving";
  return controls.jump || !grounded ? "airborne" : "waiting";
}

/**
 * Adds `frame` to the end of `frames`. One that takes no tick joins a turn right
 * before it, so that a plan never has more frames than it may.
 */
export function appendFrame(frames: Frame[], frame: Frame): void {
  const last = frames.at(-1);
  if (!last || last.power > 0 || !isInstant(last) || !isInstant(frame)) {
    frames.push(frame);
    return;
  }
  frames.pop();
  const joined = {
    ...frame,
    yaw: shortestYaw(last.yaw + frame.yaw),
    pitch: last.pitch + frame.pitch,
  };
  // Two turns can cancel out, and a frame of zeros would wait for a tick.
  if (isInstant(joined)) frames.push(joined);
}

/** The same frames with their turns, but without the throw. */
export function withoutThrow(frames: readonly Frame[]): Frame[] {
  const rest: Frame[] = [];
  for (const frame of frames) {
    const turn = { ...frame, power: 0 };
    if (!isInstant(frame) || isInstant(turn)) appendFrame(rest, turn);
  }
  return rest;
}

/** The same turn the short way round, at most half a circle either way. */
export function shortestYaw(yaw: number): number {
  return yaw - 36_000 * Math.round(yaw / 36_000);
}

/** The power of a throw after `steps` turns of the wheel. */
export function changePower(
  power: number,
  steps: number,
  powerStep: number,
): number {
  const changed = Math.round(power + steps * powerStep);
  const least = Math.max(1, Math.round(powerStep));
  return Math.min(MAX_POWER, Math.max(least, changed));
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
  { kinds, bursts, burstLeft, reserved }: Spending,
  ticksPerSlice: number,
): Segment[] {
  const segments: Segment[] = [];
  const add = (kind: SegmentKind, ticks: number, isBurst: boolean) => {
    const last = segments.at(-1);
    if (last?.kind === kind && last.isBurst === isBurst) last.ticks += ticks;
    else if (ticks > 0) segments.push({ kind, ticks, isBurst });
  };
  for (const [tick, kind] of kinds.entries()) add(kind, 1, bursts[tick]);
  const unspent = ticksPerSlice - reserved - kinds.length;
  const burst = Math.min(burstLeft, unspent);
  add("unspent", burst, true);
  add("unspent", unspent - burst, false);
  add("reserved", reserved, false);
  return segments;
}

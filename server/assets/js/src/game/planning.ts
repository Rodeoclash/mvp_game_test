import type { Frame } from "../wire";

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
export type TickKind = "moving" | "waiting" | "airborne" | "throwing";

export type SegmentKind = TickKind | "unspent";

/** Whether a zone is up, and if so, whether it can fire yet. */
export type ZoneState = "none" | "arming" | "armed";

/** A run of ticks of the same kind. */
export interface Segment {
  kind: SegmentKind;
  ticks: number;
  zone: ZoneState;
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
  /** For each tick so far. */
  zones: readonly ZoneState[];
  /** Ticks until the zone is armed that is up in the rest, or `null` without one. */
  armsIn: number | null;
}

/** Whether the keys alone make the clock run. */
export function spendsTime(controls: Controls): boolean {
  const { forward, strafe, jump, wait } = controls;
  return forward !== 0 || strafe !== 0 || jump || wait;
}

/**
 * What the tick of `frame` went to. `grounded` is whether the player stood on the ground
 * before the tick.
 */
export function frameKind(frame: Frame, grounded: boolean): TickKind {
  if (frame.throws) return "throwing";
  if (frame.forward !== 0 || frame.strafe !== 0) return "moving";
  if (frame.jump || !grounded) return "airborne";
  return "waiting";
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
  { kinds, bursts, burstLeft, zones, armsIn }: Spending,
  ticksPerSlice: number,
): Segment[] {
  const segments: Segment[] = [];
  const burstEnd = kinds.length + burstLeft;
  for (let tick = 0; tick < ticksPerSlice; tick++) {
    const kind = kinds[tick] ?? "unspent";
    const isBurst = bursts[tick] ?? tick < burstEnd;
    const zone = zones[tick] ?? zoneLater(tick - kinds.length, armsIn);
    const last = segments.at(-1);
    if (last?.kind === kind && last.isBurst === isBurst && last.zone === zone) {
      last.ticks += 1;
    } else segments.push({ kind, ticks: 1, zone, isBurst });
  }
  return segments;
}

/** The zone in the tick that comes `ticks` after the first one that is left. */
function zoneLater(ticks: number, armsIn: number | null): ZoneState {
  if (armsIn === null) return "none";
  return ticks < armsIn ? "arming" : "armed";
}

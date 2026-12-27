import { type PastEvent, weaponNote } from "../game/playback";
import type { Frame } from "../wire";

/** The index of the user. Every other player is a dummy. */
export const PLAYER = 0;

/** Hold some keys for a while, or turn left on the spot as fast as allowed. */
type Step =
  | { keys: Partial<Pick<Frame, "forward" | "strafe" | "jump">>; for: number }
  | { turnDegrees: number };

/** What each kind of dummy does, over and over. `for` is in seconds. */
const SCRIPTS = {
  still: [],
  strafe: [
    { keys: { strafe: -1 }, for: 1 },
    { keys: { strafe: 1 }, for: 1 },
  ],
  square: [{ keys: { forward: 1 }, for: 0.65 }, { turnDegrees: 90 }],
  jump: [{ keys: { jump: true }, for: 1 }],
} satisfies Record<string, readonly Step[]>;

export type DummyKind = keyof typeof SCRIPTS;

export const DUMMY_KINDS = Object.keys(SCRIPTS) as DummyKind[];

export function isDummyKind(kind: string): kind is DummyKind {
  return Object.hasOwn(SCRIPTS, kind);
}

const STILL: Frame = { forward: 0, strafe: 0, jump: false, yaw: 0, pitch: 0 };

/**
 * One round of a dummy's script, a frame per tick. `turnCap` is the largest
 * turn per tick, in centidegrees.
 */
export function scriptFrames(
  kind: DummyKind,
  tickRate: number,
  turnCap: number,
): Frame[] {
  return SCRIPTS[kind].flatMap((step: Step) => {
    if ("for" in step) {
      const ticks = Math.round(step.for * tickRate);
      return Array<Frame>(ticks).fill({ ...STILL, ...step.keys });
    }
    const turn = step.turnDegrees * 100;
    // Who cannot turn at all just keeps walking.
    const ticks = turnCap > 0 ? Math.ceil(turn / turnCap) : 0;
    return Array.from({ length: ticks }, (_, tick) => ({
      ...STILL,
      yaw: Math.min(turnCap, turn - tick * turnCap),
    }));
  });
}

/** The frames of one slice, from a script that began with the first slice. */
export function sliceOfScript(
  script: readonly Frame[],
  sliceIndex: number,
  ticksPerSlice: number,
): Frame[] {
  if (script.length === 0) return [];
  const start = sliceIndex * ticksPerSlice;
  return Array.from(
    { length: ticksPerSlice },
    (_, tick) => script[(start + tick) % script.length],
  );
}

/** The hits among `events`, in words. Only the user attacks in the sandbox. */
export function feedLines(events: readonly PastEvent[]): string[] {
  return events.flatMap(({ event }) => {
    if (event.kind !== "hit" && event.kind !== "blast_hit") return [];
    const { victim, killed } = event;
    const whom = victim === PLAYER ? "yourself" : `dummy ${victim}`;
    return [`${killed ? "killed" : "hit"} ${whom}${weaponNote(event)}`];
  });
}

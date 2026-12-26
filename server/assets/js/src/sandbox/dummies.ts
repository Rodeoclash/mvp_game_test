import type { Frame } from "../wire";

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

// None is like the yellow of the tracers.
const TINTS = [
  "#e8e8e8",
  "#2f7bff",
  "#c93cff",
  "#ff5a36",
  "#12bfae",
  "#ff6fb5",
  "#8a5a2b",
];

/** The colour that tells the player at index `player` apart. */
export function tintOf(player: number): string {
  return TINTS[player % TINTS.length];
}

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

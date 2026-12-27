import { type PastEvent, weaponNote } from "../game/playback";
import { type Frame, IDLE_FRAME } from "../wire";

/** The index of the user. Every other player is a dummy. */
export const PLAYER = 0;

/** Hold some keys for a while, or turn left on the spot. */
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

/**
 * One round of a dummy's script: the frames of each tick. A turn takes no tick, so
 * it comes with the tick after it. One at the end of the round is in its first
 * tick.
 */
export function scriptTicks(kind: DummyKind, tickRate: number): Frame[][] {
  const ticks: Frame[][] = [];
  let turns: Frame[] = [];
  for (const step of SCRIPTS[kind] as readonly Step[]) {
    if ("turnDegrees" in step) {
      turns.push({ ...IDLE_FRAME, yaw: step.turnDegrees * 100 });
      continue;
    }
    const count = Math.round(step.for * tickRate);
    for (let tick = 0; tick < count; tick++) {
      ticks.push([...turns, { ...IDLE_FRAME, ...step.keys }]);
      turns = [];
    }
  }
  if (ticks.length > 0) ticks[0].unshift(...turns);
  return ticks;
}

/** The frames of one slice, from a script that began with the first slice. */
export function sliceOfScript(
  script: readonly Frame[][],
  sliceIndex: number,
  ticksPerSlice: number,
): Frame[] {
  if (script.length === 0) return [];
  const start = sliceIndex * ticksPerSlice;
  return Array.from({ length: ticksPerSlice }, (_, tick) => {
    const frames = script[(start + tick) % script.length];
    // No round has ended yet when the match begins.
    return start + tick === 0 ? frames.slice(-1) : frames;
  }).flat();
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

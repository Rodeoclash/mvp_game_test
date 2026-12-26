import { byTestId } from "./dom";
import { buildTimeline, type TickKind } from "./planning";
import type { Session } from "./session";

/** Shows the state of the session over the 3D view. */
export class Hud {
  readonly #root: HTMLElement;
  readonly #phase: HTMLElement;
  readonly #sliceIndex: HTMLElement;
  readonly #ticksUsed: HTMLElement;
  readonly #ticksPerSlice: HTMLElement;
  readonly #secondsUsed: HTMLElement;
  readonly #secondsPerSlice: HTMLElement;
  readonly #position: HTMLElement;
  readonly #segments: HTMLElement;
  readonly #playhead: HTMLElement;
  #drawnKinds: readonly TickKind[] | null = null;
  #drawnCount = 0;

  constructor(root: HTMLElement) {
    this.#root = root;
    this.#phase = byTestId(root, "phase");
    this.#sliceIndex = byTestId(root, "slice-index");
    this.#ticksUsed = byTestId(root, "ticks-used");
    this.#ticksPerSlice = byTestId(root, "ticks-per-slice");
    this.#secondsUsed = byTestId(root, "seconds-used");
    this.#secondsPerSlice = byTestId(root, "seconds-per-slice");
    this.#position = byTestId(root, "ghost-position");
    this.#segments = byTestId(root, "timeline-segments");
    this.#playhead = byTestId(root, "playhead");
  }

  update(session: Session, tickRate: number): void {
    const { phase, playhead, pose, slice, ticksPerSlice } = session;
    this.#root.dataset.phase = phase;
    setText(this.#phase, phase.toUpperCase());
    setText(this.#sliceIndex, String(slice.index));
    const position = [pose.x, pose.y, pose.z];
    setText(this.#position, position.map((v) => v.toFixed(2)).join(" "));

    this.#playhead.hidden = playhead === null;
    if (playhead !== null) {
      this.#playhead.style.left = `${(100 * playhead) / ticksPerSlice}%`;
    }

    // The session only ever appends to `kinds` or replaces it.
    const { kinds } = slice;
    if (kinds === this.#drawnKinds && kinds.length === this.#drawnCount) return;
    this.#drawnKinds = kinds;
    this.#drawnCount = kinds.length;
    setText(this.#ticksUsed, String(kinds.length));
    setText(this.#ticksPerSlice, String(ticksPerSlice));
    setText(this.#secondsUsed, (kinds.length / tickRate).toFixed(2));
    setText(this.#secondsPerSlice, (ticksPerSlice / tickRate).toFixed(2));
    this.#segments.replaceChildren(
      ...buildTimeline(kinds, ticksPerSlice).map(({ kind, ticks }) => {
        const segment = document.createElement("div");
        segment.dataset.testid = "timeline-segment";
        segment.dataset.kind = kind;
        segment.dataset.ticks = String(ticks);
        segment.style.width = `${(100 * ticks) / ticksPerSlice}%`;
        return segment;
      }),
    );
  }
}

function setText(element: HTMLElement, text: string): void {
  if (element.textContent !== text) element.textContent = text;
}

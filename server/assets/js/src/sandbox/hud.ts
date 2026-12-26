import { byTestId } from "./dom";
import { tintOf } from "./dummies";
import { buildTimeline, type TickKind } from "./planning";
import { type Body, feedLines, type PastEvent } from "./playback";
import { PLAYER, type Session, type ZoneRefusal } from "./session";

const NOTICE_MS = 2000;
// Ticks that the marker of a hit stays around the crosshair.
const HIT_MARKER_TICKS = 8;
const FEED_LINES = 8;

const REFUSALS: Record<ZoneRefusal, string> = {
  no_surface: "Nothing to anchor a zone to there",
  no_budget: "Not enough time left for that zone",
  no_zone: "Place a zone first",
  no_previous: "The last slice had no zone",
  not_visible: "The last zone is out of sight from here",
};

/** Shows the state of the session over the 3D view. */
export class Hud {
  readonly #root: HTMLElement;
  readonly #phase: HTMLElement;
  readonly #sliceIndex: HTMLElement;
  readonly #ticksUsed: HTMLElement;
  readonly #ticksUsable: HTMLElement;
  readonly #ticksReserved: HTMLElement;
  readonly #ticksPerSlice: HTMLElement;
  readonly #secondsUsed: HTMLElement;
  readonly #secondsUsable: HTMLElement;
  readonly #secondsReserved: HTMLElement;
  readonly #position: HTMLElement;
  readonly #segments: HTMLElement;
  readonly #playhead: HTMLElement;
  readonly #zone: HTMLElement;
  readonly #zoneStatus: HTMLElement;
  readonly #zoneRadius: HTMLElement;
  readonly #notice: HTMLElement;
  readonly #hitMarker: HTMLElement;
  readonly #health: HTMLElement;
  readonly #frags: HTMLElement;
  readonly #bulletCount: HTMLElement;
  readonly #dummies: HTMLElement;
  readonly #events: HTMLElement;
  #drawnKinds: readonly TickKind[] | null = null;
  #drawnCount = 0;
  #drawnReserved = 0;
  #noticeTimer = 0;

  constructor(root: HTMLElement) {
    this.#root = root;
    this.#phase = byTestId(root, "phase");
    this.#sliceIndex = byTestId(root, "slice-index");
    this.#ticksUsed = byTestId(root, "ticks-used");
    this.#ticksUsable = byTestId(root, "ticks-usable");
    this.#ticksReserved = byTestId(root, "ticks-reserved");
    this.#ticksPerSlice = byTestId(root, "ticks-per-slice");
    this.#secondsUsed = byTestId(root, "seconds-used");
    this.#secondsUsable = byTestId(root, "seconds-usable");
    this.#secondsReserved = byTestId(root, "seconds-reserved");
    this.#position = byTestId(root, "ghost-position");
    this.#segments = byTestId(root, "timeline-segments");
    this.#playhead = byTestId(root, "playhead");
    this.#zone = byTestId(root, "zone");
    this.#zoneStatus = byTestId(root, "zone-status");
    this.#zoneRadius = byTestId(root, "zone-radius");
    this.#notice = byTestId(root, "zone-notice");
    this.#hitMarker = byTestId(root, "hit-marker");
    this.#health = byTestId(root, "health");
    this.#frags = byTestId(root, "frags");
    this.#bulletCount = byTestId(root, "bullet-count");
    this.#dummies = byTestId(root, "dummies");
    this.#events = byTestId(root, "events");
  }

  /** Says for a moment why a zone was refused. */
  refuse(refusal: ZoneRefusal): void {
    this.#notice.textContent = REFUSALS[refusal];
    this.#notice.hidden = false;
    window.clearTimeout(this.#noticeTimer);
    this.#noticeTimer = window.setTimeout(() => {
      this.#notice.hidden = true;
    }, NOTICE_MS);
  }

  update(session: Session, tickRate: number, fullHealth: number): void {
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

    this.#updateZone(session);
    const { bodies, events } = session;
    setText(this.#health, String(bodies[PLAYER].health));
    setText(this.#frags, String(slice.start.players[PLAYER].frags));
    setText(this.#bulletCount, String(session.tracers.length));
    this.#updateDummies(bodies.slice(PLAYER + 1), fullHealth);
    this.#updateFeed(events);
    this.#updateHitMarker(playhead === null ? [] : events);
    this.#updateBudget(session, tickRate);
  }

  #updateZone({ zone }: Session): void {
    const status = zone ? (zone.live ? "live" : "not live") : "none";
    if (this.#zone.dataset.zone !== status) this.#zone.dataset.zone = status;
    setText(this.#zoneStatus, status);
    setText(this.#zoneRadius, zone ? `${zone.radius.toFixed(2)} m` : "");
  }

  #updateDummies(dummies: readonly Body[], fullHealth: number): void {
    if (this.#dummies.childElementCount !== dummies.length) {
      this.#dummies.replaceChildren(
        ...dummies.map((_, index) => {
          const player = PLAYER + 1 + index;
          const row = document.createElement("li");
          row.dataset.testid = "dummy";
          row.dataset.player = String(player);
          row.style.setProperty("--tint", tintOf(player));
          return row;
        }),
      );
    }
    for (const [index, { health, alive }] of dummies.entries()) {
      const row = this.#dummies.children[index] as HTMLElement;
      const text = `Dummy ${row.dataset.player}: ${alive ? health : "dead"}`;
      if (row.textContent === text) continue;
      row.textContent = text;
      row.dataset.health = String(health);
      row.dataset.alive = String(alive);
      const share = `${(100 * health) / fullHealth}%`;
      row.style.setProperty("--health", share);
    }
  }

  #updateFeed(events: readonly PastEvent[]): void {
    const lines = feedLines(events).slice(-FEED_LINES).join("\n");
    setText(this.#events, lines);
  }

  #updateHitMarker(events: readonly PastEvent[]): void {
    const hit = events.findLast(
      ({ event, age }) =>
        event.kind === "hit" &&
        event.owner === PLAYER &&
        age < HIT_MARKER_TICKS,
    )?.event;
    this.#hitMarker.hidden = !hit;
    if (hit?.kind === "hit") {
      this.#hitMarker.dataset.hit = hit.killed ? "kill" : "hit";
    }
  }

  #updateBudget({ slice, ticksPerSlice }: Session, tickRate: number): void {
    // The session only ever appends to `kinds` or replaces it.
    const { kinds, reserved } = slice;
    if (
      kinds === this.#drawnKinds &&
      kinds.length === this.#drawnCount &&
      reserved === this.#drawnReserved
    ) {
      return;
    }
    this.#drawnKinds = kinds;
    this.#drawnCount = kinds.length;
    this.#drawnReserved = reserved;
    const usable = ticksPerSlice - reserved;
    setText(this.#ticksUsed, String(kinds.length));
    setText(this.#ticksUsable, String(usable));
    setText(this.#ticksReserved, String(reserved));
    setText(this.#ticksPerSlice, String(ticksPerSlice));
    setText(this.#secondsUsed, (kinds.length / tickRate).toFixed(2));
    setText(this.#secondsUsable, (usable / tickRate).toFixed(2));
    setText(this.#secondsReserved, (reserved / tickRate).toFixed(2));
    this.#segments.replaceChildren(
      ...buildTimeline(kinds, reserved, ticksPerSlice).map(
        ({ kind, ticks }) => {
          const segment = document.createElement("div");
          segment.dataset.testid = "timeline-segment";
          segment.dataset.kind = kind;
          segment.dataset.ticks = String(ticks);
          segment.style.width = `${(100 * ticks) / ticksPerSlice}%`;
          return segment;
        },
      ),
    );
  }
}

function setText(element: HTMLElement, text: string): void {
  if (element.textContent !== text) element.textContent = text;
}

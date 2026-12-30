import { MAX_WATCHES, type Vec3, type Watch } from "../wire";
import { byTestId, setText } from "./dom";
import { buildTimeline, type TickKind } from "./planning";
import type { PastEvent } from "./playback";
import type { Refusal, Session, SettlingWatch, ShownZone } from "./session";
import type { Constants } from "./settings";
import { tintOf } from "./tint";

const NOTICE_MS = 2000;
// Ticks that the marker of a hit stays around the crosshair.
const HIT_MARKER_TICKS = 8;
const FEED_LINES = 5;

const REFUSALS: Record<Refusal, string> = {
  no_surface: "Nothing to anchor a zone to there",
  no_time: "The slice is full",
  too_many_zones: `Only ${MAX_WATCHES} zones fit into a plan`,
  nothing_up: "No zone is up here",
  kept_size: "A kept zone keeps its size: click to raise a new one",
  nothing_to_keep: "No zone was up as the last slice ended",
  not_at_start: "A zone can only be kept at the start of the plan",
  no_grenade: "Your next grenade is not ready yet",
  no_throw_budget: "No time left to throw a grenade",
};

/** Something else to show over the view, updated with every frame. */
export interface HudPart {
  update(session: Session, constants: Constants): void;
}

export interface HudOptions {
  /** Puts what happened in a slice into words, a line for each. */
  feedLines(events: readonly PastEvent[]): string[];
  /** The names of all players by index. A new match has a new array. */
  names(): readonly string[];
  /** What only this kind of match shows. */
  parts: readonly HudPart[];
}

/** Shows the state of the session over the 3D view. */
export class Hud {
  readonly #root: HTMLElement;
  readonly #options: HudOptions;
  readonly #phase: HTMLElement;
  readonly #sliceIndex: HTMLElement;
  readonly #ticksUsed: HTMLElement;
  readonly #ticksPerSlice: HTMLElement;
  readonly #secondsUsed: HTMLElement;
  readonly #secondsPerSlice: HTMLElement;
  readonly #position: HTMLElement;
  readonly #burstLeft: HTMLElement;
  readonly #burstBanks: HTMLElement;
  readonly #segments: HTMLElement;
  readonly #watches: HTMLElement;
  readonly #playhead: HTMLElement;
  readonly #zone: HTMLElement;
  readonly #zoneStatus: HTMLElement;
  readonly #zoneRadius: HTMLElement;
  readonly #zoneAim: HTMLElement;
  readonly #zoneAge: HTMLElement;
  readonly #grenade: HTMLElement;
  readonly #grenadeDistance: HTMLElement;
  readonly #grenadeStatus: HTMLElement;
  readonly #liveGrenades: HTMLElement;
  readonly #notice: HTMLElement;
  readonly #hitMarker: HTMLElement;
  readonly #help: HTMLElement;
  readonly #health: HTMLElement;
  readonly #healthBar: HTMLElement;
  readonly #frags: HTMLElement;
  readonly #bulletCount: HTMLElement;
  readonly #events: HTMLElement;
  #drawnKinds: readonly TickKind[] | null = null;
  #drawnCount = 0;
  #drawnWatches: readonly Watch[] = [];
  #noticeTimer = 0;

  constructor(root: HTMLElement, options: HudOptions) {
    this.#root = root;
    this.#options = options;
    this.#phase = byTestId(root, "phase");
    this.#sliceIndex = byTestId(root, "slice-index");
    this.#ticksUsed = byTestId(root, "ticks-used");
    this.#ticksPerSlice = byTestId(root, "ticks-per-slice");
    this.#secondsUsed = byTestId(root, "seconds-used");
    this.#secondsPerSlice = byTestId(root, "seconds-per-slice");
    this.#position = byTestId(root, "ghost-position");
    this.#burstLeft = byTestId(root, "burst-left");
    this.#burstBanks = byTestId(root, "burst-banks");
    this.#segments = byTestId(root, "timeline-segments");
    this.#watches = byTestId(root, "timeline-watches");
    this.#playhead = byTestId(root, "playhead");
    this.#zone = byTestId(root, "zone");
    this.#zoneStatus = byTestId(root, "zone-status");
    this.#zoneRadius = byTestId(root, "zone-radius");
    this.#zoneAim = byTestId(root, "zone-aim");
    this.#zoneAge = byTestId(root, "zone-age");
    this.#grenade = byTestId(root, "grenade");
    this.#grenadeDistance = byTestId(root, "grenade-distance");
    this.#grenadeStatus = byTestId(root, "grenade-status");
    this.#liveGrenades = byTestId(root, "live-grenades");
    this.#notice = byTestId(root, "zone-notice");
    this.#hitMarker = byTestId(root, "hit-marker");
    this.#help = byTestId(root, "help");
    this.#health = byTestId(root, "health");
    this.#healthBar = byTestId(root, "health-bar");
    this.#frags = byTestId(root, "frags");
    this.#bulletCount = byTestId(root, "bullet-count");
    this.#events = byTestId(root, "events");
  }

  /** Says for a moment why a zone or a throw was refused. */
  refuse(refusal: Refusal): void {
    this.#notice.textContent = REFUSALS[refusal];
    this.#notice.hidden = false;
    window.clearTimeout(this.#noticeTimer);
    this.#noticeTimer = window.setTimeout(() => {
      this.#notice.hidden = true;
    }, NOTICE_MS);
  }

  /** Shows the keys, or hides them again. */
  toggleHelp(): void {
    this.#help.hidden = !this.#help.hidden;
  }

  update(session: Session, constants: Constants): void {
    const { player, phase, playhead, pose, slice, ticksPerSlice } = session;
    this.#root.dataset.phase = phase;
    setText(this.#phase, phase.toUpperCase());
    setText(this.#sliceIndex, String(slice.index));
    const position = [pose.x, pose.y, pose.z];
    setText(this.#position, position.map((v) => v.toFixed(2)).join(" "));

    this.#playhead.hidden = playhead === null;
    if (playhead !== null) {
      this.#playhead.style.left = `${(100 * playhead) / ticksPerSlice}%`;
    }

    this.#updateZone(session, constants.tick_rate);
    this.#updateGrenades(session, constants);
    const { bodies, events } = session;
    const health = bodies[player]?.health ?? 0;
    setText(this.#health, String(health));
    const share = `${(100 * health) / constants.player_health}%`;
    this.#healthBar.style.setProperty("--health", share);
    setText(this.#frags, String(slice.start.players[player].frags));
    setText(this.#bulletCount, String(session.tracers.length));
    this.#updateFeed(events);
    this.#updateHitMarker(playhead === null ? [] : events, player);
    this.#updateBudget(session, constants.tick_rate);
    for (const part of this.#options.parts) part.update(session, constants);
  }

  #updateZone(session: Session, tickRate: number): void {
    const { zone } = session;
    const status = zoneStatus(zone);
    if (this.#zone.dataset.zone !== status) this.#zone.dataset.zone = status;
    setText(this.#zoneStatus, status);
    // Without a zone, this is about the next one, unless the plan is not on screen.
    const isShown = zone !== null || session.phase === "planning";
    const { radius, aimTicks } = zone ?? {
      radius: session.nextRadius,
      aimTicks: session.nextAimTicks,
    };
    setText(this.#zoneRadius, isShown ? `${radius.toFixed(2)} m` : "");
    const aim = (aimTicks.now / tickRate).toFixed(2);
    setText(this.#zoneAim, isShown ? `Aims in ${aim} s at best` : "");
    setText(this.#zoneAge, zone ? ageText(zone, tickRate) : "");
    this.#zoneAge.hidden = zone === null;
  }

  #updateGrenades(session: Session, constants: Constants): void {
    const { state, text, distance } = grenadeStatus(session);
    this.#grenade.dataset.grenade = state;
    setText(this.#grenadeStatus, text);
    setText(this.#grenadeDistance, distance);

    const { grenades, pose, player } = session;
    const list = this.#liveGrenades;
    while (list.children.length > grenades.length) list.lastChild?.remove();
    while (list.children.length < grenades.length) {
      const row = document.createElement("li");
      row.dataset.testid = "live-grenade";
      list.append(row);
    }
    const names = this.#options.names();
    for (const [i, { owner, pos, fuse }] of grenades.entries()) {
      const whose = owner === player ? "Your" : `${names[owner]}'s`;
      const seconds = (fuse / constants.tick_rate).toFixed(1);
      const { x, y, z } = pose;
      const metres = Math.hypot(pos.x - x, pos.y - y, pos.z - z).toFixed(1);
      const text = `${whose} grenade: ${seconds} s, ${metres} m away, reaches ${constants.grenade_radius} m`;
      setText(list.children[i] as HTMLElement, text);
    }
  }

  #updateFeed(events: readonly PastEvent[]): void {
    const lines = this.#options.feedLines(events).slice(-FEED_LINES);
    setText(this.#events, lines.join("\n"));
  }

  #updateHitMarker(events: readonly PastEvent[], player: number): void {
    const hit = events.findLast(
      ({ event, age }) =>
        (event.kind === "hit" || event.kind === "blast_hit") &&
        event.owner === player &&
        event.victim !== player &&
        age < HIT_MARKER_TICKS,
    )?.event;
    this.#hitMarker.hidden = !hit;
    if (hit && "killed" in hit) {
      this.#hitMarker.dataset.hit = hit.killed ? "kill" : "hit";
    }
  }

  #updateBudget(session: Session, tickRate: number): void {
    const { slice, ticksPerSlice } = session;
    // The session only ever appends to `kinds` or replaces it, and all the rest
    // follows from it and the watches.
    const { kinds, bursts, burst, watches } = slice;
    if (
      kinds === this.#drawnKinds &&
      kinds.length === this.#drawnCount &&
      watches === this.#drawnWatches
    ) {
      return;
    }
    this.#drawnKinds = kinds;
    this.#drawnCount = kinds.length;
    this.#drawnWatches = watches;
    setText(this.#ticksUsed, String(kinds.length));
    setText(this.#ticksPerSlice, String(ticksPerSlice));
    setText(this.#secondsUsed, (kinds.length / tickRate).toFixed(2));
    setText(this.#secondsPerSlice, (ticksPerSlice / tickRate).toFixed(2));
    setText(this.#burstLeft, (burst.left / tickRate).toFixed(2));
    setText(this.#burstBanks, (burst.banks / tickRate).toFixed(2));
    this.#watches.replaceChildren(
      ...session.settlingWatches.map((watch) => band(watch, ticksPerSlice)),
    );
    const spending = { kinds, bursts, burstLeft: burst.left };
    this.#segments.replaceChildren(
      ...buildTimeline(spending, ticksPerSlice).map(
        ({ kind, ticks, isBurst }) => {
          const segment = document.createElement("div");
          segment.dataset.testid = "timeline-segment";
          segment.dataset.kind = kind;
          segment.dataset.ticks = String(ticks);
          segment.dataset.burst = String(isBurst);
          segment.style.width = `${(100 * ticks) / ticksPerSlice}%`;
          return segment;
        },
      ),
    );
  }
}

/** A watch on the timeline, with the part in which it is settled inside. */
function band(
  { start, end, settledAt, isKept }: SettlingWatch,
  ticksPerSlice: number,
): HTMLElement {
  const element = document.createElement("div");
  element.dataset.testid = "timeline-watch";
  element.dataset.start = String(start);
  element.dataset.end = String(end);
  element.dataset.settled = String(settledAt);
  element.dataset.kept = String(isKept);
  element.style.left = `${(100 * start) / ticksPerSlice}%`;
  element.style.width = `${(100 * (end - start)) / ticksPerSlice}%`;
  const settled = document.createElement("div");
  settled.style.width = `${(100 * (end - settledAt)) / (end - start)}%`;
  element.append(settled);
  return element;
}

/** For how long a zone has been live. */
function ageText({ age, aimTicks }: ShownZone, tickRate: number): string {
  const { settleTicks } = aimTicks;
  const isSettled = settleTicks > 0 && age >= settleTicks;
  const text = `Watched for ${(age / tickRate).toFixed(2)} s`;
  return isSettled ? `${text}, settled` : text;
}

/** Whether a zone is up, and what it does. */
export function zoneStatus(zone: ShownZone | null): string {
  if (!zone) return "down";
  if (zone.aimed) return zone.aimed < 1 ? "aiming" : "locked";
  return zone.live ? "live" : "not live";
}

export interface GrenadeStatus {
  /** A keyword for the style. */
  state: "armed" | "set" | "ready" | "waiting";
  text: string;
  /** How far the throw gets, or an empty string without one. */
  distance: string;
}

/** What the grenade of the user is up to in the slice on screen. */
export function grenadeStatus({
  slice,
  phase,
  isArmed,
  armedThrow,
  grenadeWait,
}: Pick<
  Session,
  "slice" | "phase" | "isArmed" | "armedThrow" | "grenadeWait"
>): GrenadeStatus {
  if (isArmed) {
    const distance = distanceText(armedThrow?.path);
    return { state: "armed", text: "armed", distance };
  }
  if (slice.grenade) {
    const text = phase === "planning" ? "set" : "thrown";
    return { state: "set", text, distance: distanceText(slice.grenade.path) };
  }
  if (grenadeWait === 0) return { state: "ready", text: "ready", distance: "" };
  const slices = grenadeWait === 1 ? "slice" : "slices";
  const text = `ready in ${grenadeWait} ${slices}`;
  return { state: "waiting", text, distance: "" };
}

/** `path` is where the grenade goes, if there still is time to throw it. */
function distanceText(path: readonly Vec3[] = []): string {
  const [first] = path;
  const last = path.at(-1);
  if (!first || !last) return "";
  const metres = Math.hypot(last.x - first.x, last.z - first.z);
  return `${metres.toFixed(1)} m`;
}

export interface PlayerRowsOptions {
  /** Given to every row. */
  testId: string;
  /** The names of all players by index. A new match has a new array. */
  names(): readonly string[];
  /** Something to add about a player, or an empty string. */
  note?(player: number): string;
}

/** Lists every player but the user, with a bar for the health. */
export class PlayerRows implements HudPart {
  readonly #list: HTMLElement;
  readonly #options: PlayerRowsOptions;
  #names: readonly string[] = [];

  constructor(list: HTMLElement, options: PlayerRowsOptions) {
    this.#list = list;
    this.#options = options;
  }

  update({ bodies, player: user }: Session, constants: Constants): void {
    const names = this.#options.names();
    if (names !== this.#names) {
      this.#names = names;
      const players = [...names.keys()].filter((player) => player !== user);
      this.#list.replaceChildren(...players.map((player) => this.#row(player)));
    }
    for (const row of this.#list.children as HTMLCollectionOf<HTMLElement>) {
      const player = Number(row.dataset.player);
      const body = bodies[player];
      const status = body ? (body.alive ? body.health : "dead") : "unseen";
      const notes = [body?.isBurst && "burst", this.#options.note?.(player)];
      const text = [
        `${names[player]}: ${status}`,
        ...notes.filter(Boolean),
      ].join(", ");
      if (row.textContent === text) continue;
      row.textContent = text;
      const health = body?.health ?? 0;
      row.dataset.health = body ? String(health) : "";
      row.dataset.alive = body ? String(body.alive) : "";
      const share = `${(100 * health) / constants.player_health}%`;
      row.style.setProperty("--health", share);
    }
  }

  #row(player: number): HTMLElement {
    const row = document.createElement("li");
    row.dataset.testid = this.#options.testId;
    row.dataset.player = String(player);
    row.style.setProperty("--tint", tintOf(player));
    return row;
  }
}

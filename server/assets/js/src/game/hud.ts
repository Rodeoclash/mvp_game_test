import type { Arming } from "../sim";
import type { ZoneEvent } from "../wire";
import { byTestId, setText } from "./dom";
import { buildTimeline, type TickKind } from "./planning";
import type { PastEvent } from "./playback";
import type {
  NextZone,
  Refusal,
  Session,
  ShownZone,
  ThrowPath,
} from "./session";
import type { Constants } from "./settings";
import { tintOf } from "./tint";

const NOTICE_MS = 2000;
// Ticks that the marker of a hit stays around the crosshair.
const HIT_MARKER_TICKS = 8;
const FEED_LINES = 5;

const REFUSALS: Record<Refusal, string> = {
  plan_ended: "The zone ends the plan: right click takes it back",
  no_time_for_zone: "No time left for a zone",
  no_time_to_drop: "No time left to drop the zone",
  no_grenade: "Your next grenade is not ready yet",
  no_throw_budget: "No time left to throw a grenade",
};

const DROPPED = "That drops the zone of the last slice";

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
  readonly #secondsArmed: HTMLElement;
  readonly #position: HTMLElement;
  readonly #burstLeft: HTMLElement;
  readonly #burstBanks: HTMLElement;
  readonly #segments: HTMLElement;
  readonly #playhead: HTMLElement;
  readonly #zone: HTMLElement;
  readonly #zoneStatus: HTMLElement;
  readonly #zoneRadius: HTMLElement;
  readonly #zoneArming: HTMLElement;
  readonly #zoneNext: HTMLElement;
  readonly #zoneNextArming: HTMLElement;
  readonly #looking: HTMLElement;
  readonly #zoneReason: HTMLElement;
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
  #drawnEvent: ZoneEvent | null = null;
  #saidDrop = false;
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
    this.#secondsArmed = byTestId(root, "seconds-armed");
    this.#position = byTestId(root, "ghost-position");
    this.#burstLeft = byTestId(root, "burst-left");
    this.#burstBanks = byTestId(root, "burst-banks");
    this.#segments = byTestId(root, "timeline-segments");
    this.#playhead = byTestId(root, "playhead");
    this.#zone = byTestId(root, "zone");
    this.#zoneStatus = byTestId(root, "zone-status");
    this.#zoneRadius = byTestId(root, "zone-radius");
    this.#zoneArming = byTestId(root, "zone-arming");
    this.#zoneNext = byTestId(root, "zone-next");
    this.#zoneNextArming = byTestId(root, "zone-next-arming");
    this.#looking = byTestId(root, "looking-around");
    this.#zoneReason = byTestId(root, "zone-reason");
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

  /** Says for a moment why something was refused. */
  refuse(refusal: Refusal): void {
    this.#say(REFUSALS[refusal]);
  }

  #say(text: string): void {
    this.#notice.textContent = text;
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
    // Adding 0 makes a place just below it a 0 as well, and not a -0.
    const rounded = position.map((v) => Math.round(100 * v) / 100 + 0);
    setText(this.#position, rounded.map((v) => v.toFixed(2)).join(" "));

    this.#playhead.hidden = playhead === null;
    if (playhead !== null) {
      this.#playhead.style.left = `${(100 * playhead) / ticksPerSlice}%`;
    }

    this.#updateZone(session, constants);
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

  #updateZone(session: Session, constants: Constants): void {
    const { zone, nextZone, phase, isLookingAround, dropsZone } = session;
    const status = zoneStatus(zone);
    if (this.#zone.dataset.zone !== status) this.#zone.dataset.zone = status;
    setText(this.#zoneStatus, status);
    const seconds = (ticks: number) => (ticks / constants.tick_rate).toFixed(2);
    // Says it for a zone that does not get to fire in this slice, and for one that is
    // quicker, as its owner has not moved since the one before it.
    const arms = ({ ticks, full }: Arming, isInTime: boolean, turns = 0) => {
      const start = ticks < full ? "Re-aim: arms" : "Arms";
      const end = isInTime ? "" : ": next slice";
      return `${start} in ${seconds(turns + ticks)} s${end}`;
    };
    setText(this.#zoneRadius, zone ? zoneSize(zone) : "");
    const isPlanning = phase === "planning";
    let arming = "";
    if (zone?.arming && zone.armed === null) {
      arming = arms(zone.arming, session.armsInTime);
    } else if (zone && zone.armed !== null && zone.armed < 1) {
      const { armed, armTicks } = zone;
      arming = `Arming ${seconds(armed * armTicks)} / ${seconds(armTicks)} s`;
    }
    setText(this.#zoneArming, arming);
    this.#zone.dataset.held = String(isPlanning && zone?.isHeld === true);
    // What a click would give.
    setText(this.#zoneNext, nextZone ? `Click: ${zoneSize(nextZone)}` : "");
    setText(
      this.#zoneNextArming,
      nextZone
        ? arms(nextZone.arming, nextZone.isInTime, nextZone.turnTicks)
        : "",
    );
    const isHidden = phase === "planning" && zone?.live === false;
    setText(this.#zoneReason, isHidden ? hiddenReason(session) : "");
    setText(
      this.#looking,
      isLookingAround ? "Looking around: not planned" : "",
    );
    if (dropsZone && !this.#saidDrop) this.#say(DROPPED);
    this.#saidDrop = dropsZone;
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
    // The session only ever appends to `kinds` or replaces it, and all the rest
    // follows from it and what the plan does about the zone.
    const { slice, ticksPerSlice } = session;
    const { kinds, bursts, burst, event, zones, zone } = slice;
    if (
      kinds === this.#drawnKinds &&
      kinds.length === this.#drawnCount &&
      event === this.#drawnEvent
    ) {
      return;
    }
    this.#drawnKinds = kinds;
    this.#drawnCount = kinds.length;
    this.#drawnEvent = event;
    setText(this.#ticksUsed, String(kinds.length));
    setText(this.#ticksPerSlice, String(ticksPerSlice));
    setText(this.#secondsUsed, (kinds.length / tickRate).toFixed(2));
    setText(this.#secondsPerSlice, (ticksPerSlice / tickRate).toFixed(2));
    setText(this.#burstLeft, (burst.left / tickRate).toFixed(2));
    setText(this.#burstBanks, (burst.banks / tickRate).toFixed(2));
    const burstLeft = burst.left;
    const armsIn = zone && zone.armTicks - zone.age;
    const spending = { kinds, bursts, burstLeft, zones, armsIn };
    const timeline = buildTimeline(spending, ticksPerSlice);
    const armed = timeline
      .filter(({ zone }) => zone === "armed")
      .reduce((total, { ticks }) => total + ticks / tickRate, 0);
    const isUp = timeline.some(({ zone }) => zone !== "none");
    setText(this.#secondsArmed, isUp ? `${armed.toFixed(2)} s armed` : "");
    this.#segments.replaceChildren(
      ...timeline.map(({ kind, ticks, zone, isBurst }) => {
        const segment = document.createElement("div");
        segment.dataset.testid = "timeline-segment";
        segment.dataset.kind = kind;
        segment.dataset.ticks = String(ticks);
        segment.dataset.zone = zone;
        segment.dataset.burst = String(isBurst);
        segment.style.width = `${(100 * ticks) / ticksPerSlice}%`;
        return segment;
      }),
    );
  }
}

/** How large a zone is, and how far away if that is known. */
function zoneSize({ radius, arming }: ShownZone | NextZone): string {
  const size = `${radius.toFixed(2)} m`;
  return arming ? `${size} at ${arming.distance.toFixed(0)} m` : size;
}

/** Why the zone would not fire from where the ghost is at the end of the plan. */
function hiddenReason({ slice: { event, kinds } }: Session): string {
  // It was in sight when it was placed, and only a fall can change that.
  const isBeside = event !== null && event.tick === kinds.length;
  return isBeside ? "Outside the planned view" : "Its point is out of sight";
}

function zoneStatus(zone: ShownZone | null): string {
  if (!zone) return "not placed";
  if (!zone.live) return "not live";
  if (zone.armed === null) return "placed";
  return zone.armed < 1 ? "arming" : "armed";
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
    const distance = distanceText(armedThrow);
    return { state: "armed", text: "armed", distance };
  }
  if (slice.grenade) {
    const text = phase === "planning" ? "set" : "thrown";
    return { state: "set", text, distance: distanceText(slice.grenade) };
  }
  if (grenadeWait === 0) return { state: "ready", text: "ready", distance: "" };
  const slices = grenadeWait === 1 ? "slice" : "slices";
  const text = `ready in ${grenadeWait} ${slices}`;
  return { state: "waiting", text, distance: "" };
}

/** `path` is where the grenade goes, if there still is time to throw it. */
function distanceText(path: ThrowPath | null): string {
  const first = path?.at(0);
  const last = path?.at(-1);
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

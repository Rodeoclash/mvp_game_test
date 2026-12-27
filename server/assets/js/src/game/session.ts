import type { Burst, Sim } from "../sim";
import {
  decodeState,
  decodeTrace,
  encodePlan,
  type Frame,
  type Grenade,
  MAX_FRAME_TURN,
  MAX_PITCH,
  type Pose,
  type State,
  type Throw,
  type Tick,
  type Turn,
  type Vec3,
  type Zone,
} from "../wire";
import {
  type Controls,
  clampTurn,
  IDLE,
  resizeRadius,
  spendsTime,
  type TickKind,
  takeTurn,
  tickKind,
} from "./planning";
import {
  type Bodies,
  bodiesAt,
  eventsUntil,
  finalVelocities,
  grenadesAt,
  interpolate,
  liveGrenades,
  type PastEvent,
  poseAt,
  type Snapshot,
  type Tracer,
  tracersAt,
  wrapYaw,
  yawBetween,
} from "./playback";

// After a stall, such as a hidden tab, drop the time that was missed.
const MAX_CATCH_UP_SECONDS = 0.25;

// The wheel brings a throw no closer than this many metres.
const MIN_THROW_DISTANCE = 1;

export type Phase = "planning" | "action" | "replay";

/** Why a zone was not placed or resized, or a throw not aimed. */
export type Refusal =
  | "no_surface"
  | "no_budget"
  | "no_zone"
  | "no_previous"
  | "not_visible"
  | "no_grenade"
  | "no_target"
  | "no_throw_budget";

export interface SessionOptions {
  /** The index of the user among the players. */
  player: number;
  tickRate: number;
  playbackSpeed: number;
  /** Metres. */
  zone: { minRadius: number; maxRadius: number; resizeStep: number };
  /** Metres that one step of the wheel moves a throw. */
  throwStep: number;
  /** Ticks from the blast of a grenade until its owner has the next one. */
  grenadeCooldownTicks: number;
}

/** What a session tells the driver that owns it. */
export interface SessionListener {
  /** `Session.plan` may have changed. Can come many times per frame. */
  onPlanChange?(): void;
  /**
   * The user is done. The plan is locked until the driver unlocks it or moves
   * on with `play`, which it may do right away.
   */
  onCommit(plan: Uint8Array): void;
}

/** A throw with where it goes: a place for each tick, up to the blast. */
export interface PlannedThrow extends Throw {
  path: readonly Vec3[];
  /** Metres from the thrower to the target, across the ground. */
  distance: number;
}

/** A slice as planned or as played: `path[n]` is the pose at tick `n`. */
interface Slice {
  index: number;
  start: State;
  path: Pose[];
  kinds: TickKind[];
  /** For each tick of `kinds`, whether it was a burst tick. */
  bursts: boolean[];
  /** What the plan leaves of the banked time, and what it banks. */
  burst: Burst;
  /** A slice has a zone or a throw or neither, but never both. */
  zone: Zone | null;
  grenade: PlannedThrow | null;
  /** Ticks at the end that the zone or the throw takes from the plan. */
  reserved: number;
}

/** `ticks[n]` leads from `snapshots[n]` to `snapshots[n + 1]`. */
interface PlayedSlice extends Slice {
  snapshots: readonly Snapshot[];
  ticks: readonly Tick[];
}

/** What a slice begins with, and how fast everyone was moving until then. */
interface SliceStart {
  bytes: Uint8Array;
  state: State;
  velocities: readonly Vec3[];
}

/** A zone to draw. `live` is what the simulation says about it. */
export interface ShownZone extends Zone {
  live: boolean;
}

/**
 * One user's side of a match: plan a slice, commit it, watch it, plan the next.
 * It never resolves a slice. The driver does, or has the server do it, and
 * hands the outcome to `play`. `sim` must stay initialised with the same
 * config.
 */
export class Session {
  readonly player: number;
  readonly ticksPerSlice: number;

  /** Whether the plan can no longer change. The next slice unlocks it. */
  isLocked = false;

  readonly #sim: Sim;
  readonly #options: SessionOptions;
  readonly #listener: SessionListener;

  #phase: Phase = "planning";
  #start!: SliceStart;
  #ghostState!: Uint8Array;
  #frames!: Frame[];
  #planned!: Slice;
  #played: PlayedSlice | null = null;

  // The ghost before the latest tick, to draw it moving between ticks.
  #previousGhost!: Pose;
  // The turn cap before the latest tick.
  #previousTurnCap!: number;
  // The turn of the hand that no frame carries yet.
  #pendingTurn!: Turn;
  // Whether the planned zone is live, or `null` until someone asks again.
  #zoneLive: boolean | null = null;
  // Ticks owed to the ghost walk, or the position in the playback.
  #clock = 0;

  /** Plans from `state`, the start of a slice. */
  constructor(
    sim: Sim,
    options: SessionOptions,
    listener: SessionListener,
    state: Uint8Array,
  ) {
    this.#sim = sim;
    this.#options = options;
    this.#listener = listener;
    this.player = options.player;
    this.ticksPerSlice = sim.ticksPerSlice();
    this.startFrom(state);
  }

  /**
   * Drops everything and plans from `state`, the start of a slice, without
   * knowing what led to it.
   */
  startFrom(state: Uint8Array): void {
    const decoded = decodeState(state);
    const velocities = decoded.players.map(() => ({ x: 0, y: 0, z: 0 }));
    this.#played = null;
    this.#startSlice({ bytes: state, state: decoded, velocities });
  }

  /**
   * Watches the slice that was being planned as it really went, then plans the
   * next one. `trace` leads from the start of the former to `state`, the start
   * of the latter.
   */
  play(trace: Uint8Array, state: Uint8Array): void {
    const ticks = decodeTrace(trace);
    const snapshots = [this.#start.state, ...ticks];
    this.#played = {
      ...this.#planned,
      path: snapshots.map(({ players }) => players[this.player].pose),
      snapshots,
      ticks,
    };
    this.#startSlice({
      bytes: state,
      state: decodeState(state),
      velocities: finalVelocities(snapshots, this.#options.tickRate),
    });
    this.#enter("action");
  }

  /** The plan so far, encoded, as committing it now would leave it. */
  get plan(): Uint8Array {
    const frames = [...this.#frames, ...this.#owedFrames];
    const { zone, grenade } = this.#planned;
    return encodePlan(frames, zone ?? grenade);
  }

  get phase(): Phase {
    return this.#phase;
  }

  /** The slice on screen: the one being planned or the one being watched. */
  get slice(): Readonly<Slice> {
    return this.#watched ?? this.#planned;
  }

  /** The playback position in ticks, or `null` while planning. */
  get playhead(): number | null {
    return this.#phase === "planning" ? null : this.#clock;
  }

  /**
   * What to look at right now, between ticks. While planning, the view follows
   * the hand ahead of the ghost, by at most what one tick can turn.
   */
  get pose(): Pose {
    if (this.#phase !== "planning") return poseAt(this.slice.path, this.#clock);
    const ghost = this.#ghost;
    const pose = interpolate(this.#previousGhost, ghost, this.#clock);
    // The cap drops at the end of a burst. The view must not, so it eases.
    const { turnCap } = this;
    const cap =
      this.#previousTurnCap + (turnCap - this.#previousTurnCap) * this.#clock;
    // Measured from the drawn pose, so that spending a tick does not show.
    const lead = clampTurn(
      {
        yaw: yawBetween(pose.yaw, ghost.yaw) + this.#pendingTurn.yaw,
        pitch: ghost.pitch - pose.pitch + this.#pendingTurn.pitch,
      },
      cap,
    );
    pose.yaw = wrapYaw(pose.yaw + lead.yaw);
    pose.pitch += lead.pitch;
    return pose;
  }

  /**
   * The largest turn of the next tick, in centidegrees. It is larger in a burst.
   */
  get turnCap(): number {
    return Math.min(this.#planned.burst.turnCap, MAX_FRAME_TURN);
  }

  /** Every player. While planning, as they stood when the slice began. */
  get bodies(): Bodies {
    const watched = this.#watched;
    return watched
      ? bodiesAt(watched.snapshots, this.#clock)
      : this.#start.state.players;
  }

  /**
   * Metres per second of every player just before the world froze, or `null`
   * while it is moving.
   */
  get velocities(): readonly Vec3[] | null {
    return this.#watched ? null : this.#start.velocities;
  }

  /** The bullets in flight. While planning, they hang where the slice began. */
  get tracers(): readonly Tracer[] {
    const watched = this.#watched;
    if (watched)
      return tracersAt(watched.snapshots, watched.ticks, this.#clock);
    return this.#start.state.bullets.map(({ owner, pos, vel }) => ({
      owner,
      pos,
      heading: vel,
    }));
  }

  /** The grenades that are still to go off, where they are right now. */
  get grenades(): readonly Grenade[] {
    const watched = this.#watched;
    return watched
      ? grenadesAt(watched.snapshots, watched.ticks, this.#clock)
      : liveGrenades(this.#start.state.grenades);
  }

  /**
   * How many slices after the one on screen begins the first in which the user
   * has a grenade. 0 if there is one to throw in the slice itself.
   */
  get grenadeWait(): number {
    const last = this.slice.start.grenades.find(
      ({ owner }) => owner === this.player,
    );
    if (!last) return 0;
    const ticks = last.fuse + this.#options.grenadeCooldownTicks;
    return Math.ceil(ticks / this.ticksPerSlice);
  }

  /**
   * What has happened so far in the slice being watched. While planning,
   * everything that happened in the slice before.
   */
  get events(): readonly PastEvent[] {
    if (!this.#played) return [];
    const tick = this.#watched ? this.#clock : this.ticksPerSlice;
    return eventsUntil(this.#played.ticks, tick);
  }

  /** The zone of the slice on screen. */
  get zone(): ShownZone | null {
    const { zone } = this.slice;
    if (!zone) return null;
    const watched = this.#watched;
    const live = watched
      ? watched.ticks[Math.floor(this.#clock)].players[this.player].zoneLive
      : this.#isPlannedZoneLive;
    return { ...zone, live };
  }

  /**
   * Turns the view, in centidegrees. On the spot this spends a tick for each
   * full turn cap, however long the hand takes. Anything less waits for the
   * next tick spent for any reason.
   */
  turn(yaw: number, pitch: number): void {
    if (!this.#isEditable || this.#isFull) return;
    const pending = this.#pendingTurn;
    const { pitch: from } = this.#ghost;
    const to = from + pending.pitch + pitch;
    this.#pendingTurn = {
      yaw: pending.yaw + yaw,
      pitch: Math.max(-MAX_PITCH, Math.min(MAX_PITCH, to)) - from,
    };
    this.#zoneLive = null;
    this.#listener.onPlanChange?.();
  }

  /**
   * Aims at the point of the level under the crosshair: the throw if one is
   * armed, and otherwise the zone. A zone that is already there moves and keeps
   * its size; a new one starts at the smallest.
   */
  place(): Refusal | null {
    if (!this.#isEditable) return null;
    if (this.#planned.grenade) return this.#aimThrow();
    const anchor = this.#aim(this.#ghostState, this.#ghost);
    if (!anchor) return "no_surface";
    const radius = this.#planned.zone?.radius ?? this.#options.zone.minRadius;
    return this.#setZone({ anchor, radius });
  }

  /**
   * Moves the target of an armed throw away by `steps`, or grows the zone. If
   * they are negative, brings the target closer or shrinks the zone.
   */
  adjust(steps: number): Refusal | null {
    if (!this.#isEditable) return null;
    const { zone, grenade } = this.#planned;
    if (grenade) {
      this.#moveThrow(grenade, steps);
      return null;
    }
    if (!zone) return "no_zone";
    const radius = resizeRadius(zone.radius, steps, this.#options.zone);
    return this.#setZone({ anchor: zone.anchor, radius });
  }

  /** Brings back the zone of the slice before, if its anchor is visible. */
  reuseZone(): Refusal | null {
    if (!this.#isEditable) return null;
    const zone = this.#played?.zone;
    if (!zone) return "no_previous";
    if (!this.#fits(this.#sim.zoneReservedTicks(zone.radius))) {
      return "no_budget";
    }
    return this.#isLive(zone) ? this.#setZone(zone) : "not_visible";
  }

  /** Arms a throw in place of any zone, or takes back the one that is armed. */
  toggleThrow(): Refusal | null {
    if (!this.#isEditable) return null;
    if (this.#planned.grenade) {
      this.removeAction();
      return null;
    }
    if (this.grenadeWait > 0) return "no_grenade";
    return this.#aimThrow();
  }

  /** Takes the zone or the throw out of the plan. */
  removeAction(): void {
    if (this.#isEditable) this.#setAction(null, null, 0);
  }

  /** Lets wall-clock time pass. `poll` is called once per planning tick. */
  update(seconds: number, poll: () => Controls): void {
    const { tickRate, playbackSpeed } = this.#options;
    if (this.#phase !== "planning") {
      this.#clock += seconds * tickRate * playbackSpeed;
      if (this.#clock >= this.ticksPerSlice) this.#enter("planning");
      return;
    }
    this.#clock += Math.min(seconds, MAX_CATCH_UP_SECONDS) * tickRate;
    while (this.#clock >= 1) {
      this.#clock -= 1;
      this.#previousGhost = this.#ghost;
      this.#previousTurnCap = this.turnCap;
      this.#step(poll());
    }
  }

  /**
   * Clears the whole plan, with its zone or throw, and puts the ghost back at
   * the start of the slice.
   */
  rewind(): void {
    if (!this.#isEditable) return;
    this.#startSlice(this.#start);
    this.#listener.onPlanChange?.();
  }

  /** Locks the plan and hands it to the driver. */
  commit(): void {
    if (!this.#isEditable) return;
    // Ends the plan with the view that the player sees.
    if (this.#owesTurn) this.#spendTick(IDLE);
    this.#pendingTurn = { yaw: 0, pitch: 0 };
    this.isLocked = true;
    this.#listener.onCommit(this.plan);
  }

  /** Watches the last played slice, from its start. Keeps the plan. */
  replay(): void {
    if (!this.#played) return;
    this.#enter(this.#phase === "planning" ? "replay" : this.#phase);
  }

  /** Whether the user can change the plan right now. */
  get #isEditable(): boolean {
    return this.#phase === "planning" && !this.isLocked;
  }

  get #watched(): PlayedSlice | null {
    return this.#phase === "planning" ? null : this.#played;
  }

  get #ghost(): Pose {
    const { path } = this.#planned;
    return path[path.length - 1];
  }

  get #isFull(): boolean {
    const usable = this.ticksPerSlice - this.#planned.reserved;
    return this.#frames.length >= usable;
  }

  #enter(phase: Phase): void {
    this.#phase = phase;
    this.#clock = 0;
    this.#previousGhost = this.#ghost;
    this.#previousTurnCap = this.turnCap;
  }

  #startSlice(start: SliceStart): void {
    this.#start = start;
    this.#ghostState = start.bytes;
    this.#frames = [];
    this.#pendingTurn = { yaw: 0, pitch: 0 };
    this.#zoneLive = null;
    this.isLocked = false;
    this.#planned = {
      index: start.state.sliceIndex,
      start: start.state,
      path: [start.state.players[this.player].pose],
      kinds: [],
      bursts: [],
      burst: this.#sim.burst(start.bytes, this.player, encodePlan([])),
      zone: null,
      grenade: null,
      reserved: 0,
    };
    this.#enter("planning");
  }

  /**
   * The point of the level under the crosshair of the view on screen, from the
   * eye of the user in `state`, who stands in `pose` there.
   */
  #aim(state: Uint8Array, pose: Pose): Vec3 | null {
    const { yaw, pitch } = this.pose;
    return this.#sim.aim(state, this.player, {
      yaw: Math.round(yawBetween(pose.yaw, yaw)),
      pitch: Math.round(pitch - pose.pitch),
    });
  }

  /**
   * Throws at what the view on screen has under the crosshair from where the
   * slice began, as the grenade leaves the eye at that moment.
   */
  #aimThrow(): Refusal | null {
    const { bytes, state } = this.#start;
    const target = this.#aim(bytes, state.players[this.player].pose);
    if (!target) return "no_target";
    if (!this.#fits(this.#sim.grenadeReservedTicks())) return "no_throw_budget";
    this.#setThrow(target);
    return null;
  }

  /** Moves the target at its height, on the line through the thrower. */
  #moveThrow({ target, distance }: PlannedThrow, steps: number): void {
    const { x, z } = this.#start.state.players[this.player].pose;
    const moved = Math.max(
      Math.min(distance, MIN_THROW_DISTANCE),
      distance + steps * this.#options.throwStep,
    );
    // Nobody can look straight up or down, so there always is a distance.
    const scale = moved / distance;
    this.#setThrow({
      x: x + (target.x - x) * scale,
      y: target.y,
      z: z + (target.z - z) * scale,
    });
  }

  #setThrow(target: Vec3): void {
    const { bytes, state } = this.#start;
    const { x, z } = state.players[this.player].pose;
    const path = this.#sim.grenadePath(bytes, this.player, target);
    const distance = Math.hypot(target.x - x, target.z - z);
    const reserved = this.#sim.grenadeReservedTicks();
    this.#setAction(null, { target, path, distance }, reserved);
  }

  #setZone(zone: Zone): Refusal | null {
    const reserved = this.#sim.zoneReservedTicks(zone.radius);
    if (!this.#fits(reserved)) return "no_budget";
    this.#setAction(zone, null, reserved);
    return null;
  }

  #setAction(
    zone: Zone | null,
    grenade: PlannedThrow | null,
    reserved: number,
  ): void {
    this.#planned.zone = zone;
    this.#planned.grenade = grenade;
    this.#planned.reserved = reserved;
    this.#zoneLive = null;
    this.#updateBurst();
    this.#listener.onPlanChange?.();
  }

  /** Asks the simulation again, after a change of the plan. */
  #updateBurst(): void {
    const { zone, grenade } = this.#planned;
    const plan = encodePlan(this.#frames, zone ?? grenade);
    this.#planned.burst = this.#sim.burst(this.#start.bytes, this.player, plan);
  }

  /**
   * Whether a reservation leaves room for the frames so far, and for the one
   * that a turn already on screen will take.
   */
  #fits(reserved: number): boolean {
    const used = this.#frames.length + Number(this.#owesTurn);
    return used + reserved <= this.ticksPerSlice;
  }

  get #isPlannedZoneLive(): boolean {
    const { zone } = this.#planned;
    this.#zoneLive ??= zone !== null && this.#isLive(zone);
    return this.#zoneLive;
  }

  /** Whether `zone` would be live for the ghost, with the view on screen. */
  #isLive(zone: Zone): boolean {
    const plan = encodePlan(this.#owedFrames, zone);
    return this.#sim.preview(this.#ghostState, this.player, plan).zoneLive;
  }

  #step(controls: Controls): void {
    if (this.isLocked || this.#isFull) return;
    // A slice that starts in mid-air stays frozen until the first input.
    const falling = !this.#ghost.grounded && this.#frames.length > 0;
    if (falling || spendsTime(controls) || this.#owesFullTurn) {
      this.#spendTick(controls);
    }
  }

  /** Whether the next tick would turn the ghost. */
  get #owesTurn(): boolean {
    const [{ yaw, pitch }] = takeTurn(this.#pendingTurn, this.turnCap);
    return yaw !== 0 || pitch !== 0;
  }

  /** The frame that brings the ghost to the view on screen, if it needs one. */
  get #owedFrames(): Frame[] {
    if (!this.#owesTurn) return [];
    const [turn] = takeTurn(this.#pendingTurn, this.turnCap);
    return [{ forward: 0, strafe: 0, jump: false, ...turn }];
  }

  get #owesFullTurn(): boolean {
    const { yaw, pitch } = this.#pendingTurn;
    // With a tiny cap, a tick can round down to no turn at all.
    return Math.hypot(yaw, pitch) >= this.turnCap && this.#owesTurn;
  }

  /** Adds a frame to the plan, with as much of the pending turn as fits. */
  #spendTick(controls: Controls): void {
    const { forward, strafe, jump } = controls;
    const [turn, rest] = takeTurn(this.#pendingTurn, this.turnCap);
    const frame = { forward, strafe, jump, ...turn };
    const plan = encodePlan([frame], this.#planned.zone);
    const preview = this.#sim.preview(this.#ghostState, this.player, plan);
    const [tick] = decodeTrace(preview.trace);
    this.#planned.kinds.push(tickKind(controls, this.#ghost.grounded));
    this.#planned.path.push(tick.players[0].pose);
    this.#planned.bursts.push(tick.players[0].isBurst);
    this.#ghostState = preview.state;
    this.#frames.push(frame);
    this.#updateBurst();
    // No later tick can carry the rest of a turn that outlasts the budget.
    this.#pendingTurn = this.#isFull ? { yaw: 0, pitch: 0 } : rest;
    this.#zoneLive = this.#owesTurn ? null : preview.zoneLive;
    this.#listener.onPlanChange?.();
  }
}

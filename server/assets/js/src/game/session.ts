import type { Arming, Burst, Sim, Trail } from "../sim";
import {
  ARMED,
  decodeState,
  decodeTrace,
  encodePlan,
  type Frame,
  type Grenade,
  MAX_PITCH,
  type Pose,
  type State,
  type Tick,
  type TracePlayer,
  type Turn,
  type Vec3,
  type Zone,
  type ZoneEvent,
  type ZoneUp,
} from "../wire";
import {
  type Controls,
  frameKind,
  IDLE,
  resizeRadius,
  spendsTime,
  type TickKind,
  type ZoneState,
} from "./planning";
import {
  armedAt,
  type Bodies,
  bodiesAt,
  easeViews,
  eventsUntil,
  finalVelocities,
  grenadesAt,
  interpolate,
  liveGrenades,
  metresFlown,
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

// How far the hand has to move the mouse for a turn that is meant, in centidegrees.
// One that only rests on it moves it a little all the time.
const MEANT_TURN = 500;

const NO_TRAILS: readonly Trail[] = [];

export type Phase = "planning" | "action" | "replay";

/** Why something was not done to the plan. */
export type Refusal =
  | "plan_ended"
  | "no_time_for_zone"
  | "no_time_to_drop"
  | "no_grenade"
  | "no_throw_budget";

export interface SessionOptions {
  /** The index of the user among the players. */
  player: number;
  tickRate: number;
  playbackSpeed: number;
  /** Metres. */
  zone: { minRadius: number; maxRadius: number; resizeStep: number };
  /** Wall-clock time in which the playback turns a view. */
  aimEaseSeconds: number;
  /** Whether the trails show to begin with. */
  showsTrails: boolean;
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

/** Where a throw goes: a place for each tick, up to the blast. */
export type ThrowPath = readonly Vec3[];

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
  /** What the plan does about the zone. */
  event: ZoneEvent | null;
  /** For each tick of `kinds`. */
  zones: ZoneState[];
  /** The zone that is up after the plan so far. */
  zone: ZoneUp | null;
  /** Whether that one could see its anchor. */
  isZoneLive: boolean;
  /** The throw that the plan makes. One that is only armed is not here. */
  grenade: ThrowPath | null;
}

/**
 * `ticks[n]` leads from `snapshots[n]` to `snapshots[n + 1]`. In both, everyone looks
 * where they aim.
 */
interface PlayedSlice extends Slice {
  /** The poses of the user in `snapshots`. Those in `path` look as planned. */
  views: readonly Pose[];
  snapshots: readonly Snapshot[];
  ticks: readonly Tick[];
  trails: readonly Trail[];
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
  /** Whether it is the one from the slice before. */
  isHeld: boolean;
  armTicks: number;
  /** How far it is armed, from 0 to 1. `null` while planning to place it. */
  armed: number | null;
  /** What it takes from where the ghost stands. `null` in the playback. */
  arming: Arming | null;
}

/** A zone that could be placed right now. */
export interface NextZone {
  radius: number;
  arming: Arming;
  /** Whether it can fire before the slice ends. */
  isInTime: boolean;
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
  #showsTrails: boolean;
  #nextRadius: number;

  // The ghost before the latest tick, to draw it moving between ticks.
  #previousGhost!: Pose;
  // Where the hand looks. The next frame turns there, or else the end of the plan does.
  #view!: Turn;
  // The state before the zone of the plan went up, which decides how long that takes.
  #stateBeforeZone!: Uint8Array;
  // Whether a throw follows the view, until it is made.
  #isArmed = false;
  // The armed throw, or `undefined` until someone asks again.
  #armedThrow: ThrowPath | null | undefined;
  // The zone that is up in the plan, or `undefined` until someone asks again.
  #plannedZone: ShownZone | null | undefined;
  // What a click would place, or `undefined` until someone asks again.
  #nextZone: NextZone | null | undefined;
  // Ticks owed to the ghost walk, or the position in the playback.
  #clock = 0;
  // How far the hand has moved since the replay began.
  #replayTurn: Turn = { yaw: 0, pitch: 0 };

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
    this.#showsTrails = options.showsTrails;
    this.#nextRadius = options.zone.minRadius;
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
    const { tickRate, playbackSpeed, aimEaseSeconds } = this.#options;
    const traced = decodeTrace(trace);
    const { state: start } = this.#start;
    const next = decodeState(state);
    const ticks = easeViews(
      traced,
      aimEaseSeconds * tickRate * playbackSpeed,
      start.players,
      next.players,
    );
    const snapshots = [start, ...ticks];
    const poseOf = ({ players }: State | Tick) => players[this.player].pose;
    this.#played = {
      ...this.#planned,
      path: [start, ...traced].map(poseOf),
      views: snapshots.map(poseOf),
      snapshots,
      ticks,
      trails: this.#sim.trails(trace, this.player),
    };
    this.#startSlice({
      bytes: state,
      state: next,
      velocities: finalVelocities(snapshots, tickRate),
    });
    this.#enter("action");
  }

  /** The plan so far, encoded, as committing it now would leave it. */
  get plan(): Uint8Array {
    return encodePlan(this.#frames, this.#planned.event, this.#turnToView);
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
   * What to look at right now, between ticks. While planning, the view is that of the
   * hand. In the playback, it follows the aim.
   */
  get pose(): Pose {
    const watched = this.#watched;
    if (watched) return poseAt(watched.views, this.#clock);
    const pose = interpolate(this.#previousGhost, this.#ghost, this.#clock);
    return { ...pose, yaw: wrapYaw(this.#view.yaw), pitch: this.#view.pitch };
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

  /**
   * Where the others went in the slice before, while planning and unless the user
   * has hidden them. The same array for as long as they stay the same.
   */
  get trails(): readonly Trail[] {
    const isShown = this.#showsTrails && this.#phase === "planning";
    return (isShown && this.#played?.trails) || NO_TRAILS;
  }

  /** The bullets in flight. While planning, they hang where the slice began. */
  get tracers(): readonly Tracer[] {
    const watched = this.#watched;
    if (watched)
      return tracersAt(watched.snapshots, watched.ticks, this.#clock);
    return this.#start.state.bullets.map(({ id, owner, pos, vel }) => ({
      owner,
      pos,
      heading: vel,
      flown: metresFlown(this.#played?.ticks ?? [], id, pos),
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
    // One with a long fuse can still be live after the wait.
    return last ? Math.max(1, last.wait) : 0;
  }

  /** The throw that is armed, as it would go right now. */
  get armedThrow(): ThrowPath | null {
    if (!this.#isEditable) return null;
    if (this.#armedThrow === undefined) this.#armedThrow = this.#aimedThrow();
    return this.#armedThrow;
  }

  /** Whether a throw is armed, even if there is no time left to make it. */
  get isArmed(): boolean {
    return this.#isEditable && this.#isArmed;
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

  /** The zone that is up: at the end of the plan, or at this point of the playback. */
  get zone(): ShownZone | null {
    const watched = this.#watched;
    if (!watched) {
      if (this.#plannedZone === undefined) {
        this.#plannedZone = this.#findPlannedZone();
      }
      return this.#plannedZone;
    }
    const { ticks, event, start, zone } = watched;
    const tick = Math.floor(this.#clock);
    const { isWatching, zoneLive } = ticks[tick].players[this.player];
    const isHeld = !event || tick < event.tick;
    const shown = isHeld ? start.players[this.player].zone : zone;
    if (!isWatching || !shown) return null;
    const armed = armedAt(ticks, this.player, this.#clock);
    return { ...shown, live: zoneLive, isHeld, armed, arming: null };
  }

  /**
   * What a zone would be that is placed right now under the crosshair, or `null` if
   * none can be. Its size is up to the wheel.
   */
  get nextZone(): NextZone | null {
    if (!this.#isEditable) return null;
    if (this.#nextZone === undefined) this.#nextZone = this.#findNextZone();
    return this.#nextZone;
  }

  /** Whether the zone that is up can fire before the slice being planned ends. */
  get armsInTime(): boolean {
    const { zone } = this.#planned;
    const left = this.ticksPerSlice - this.#frames.length;
    return zone !== null && zone.armTicks - zone.age < left;
  }

  /** Why the user cannot walk or throw any more, if it is the zone that ends the plan. */
  get walkRefusal(): Refusal | null {
    return this.#isEditable && this.#isPlaced ? "plan_ended" : null;
  }

  /** Whether the plan does something that drops the zone from the slice before. */
  get dropsZone(): boolean {
    const { event, start, zone } = this.#planned;
    const isHeld = start.players[this.player].zone !== null;
    return !event && isHeld && !zone;
  }

  /**
   * Turns the view, in centidegrees, which takes no time. In a replay, a turn that is
   * large enough to be meant ends it, and does not count for the plan.
   */
  turn(yaw: number, pitch: number): void {
    if (this.#phase === "replay") {
      this.#replayTurn.yaw += yaw;
      this.#replayTurn.pitch += pitch;
      const { yaw: across, pitch: up } = this.#replayTurn;
      if (Math.hypot(across, up) >= MEANT_TURN) this.endReplay();
      return;
    }
    if (!this.#isEditable) return;
    const { yaw: across, pitch: up } = this.#view;
    this.#view = {
      yaw: across + yaw,
      pitch: Math.max(-MAX_PITCH, Math.min(MAX_PITCH, up + pitch)),
    };
    this.#changed();
  }

  /**
   * Makes the throw at this point of the plan if one is armed, which spends a
   * tick. Otherwise puts the zone where the crosshair is, which ends the plan. One that
   * the plan has placed before moves there, and stays at its point of the plan.
   */
  place(): Refusal | null {
    if (!this.#isEditable) return null;
    if (this.#isArmed) return this.#makeThrow();
    const { event } = this.#planned;
    if (this.#isFull && !event?.zone) return "no_time_for_zone";
    const zone = { anchor: this.#aimedPoint, radius: this.#nextRadius };
    const tick = event?.zone ? event.tick : this.#frames.length;
    this.#setEvent({ tick, zone });
    return null;
  }

  /**
   * Grows the zone that the plan places by `steps`, or shrinks it if they are negative.
   * Without one, this is about the next one that is placed.
   */
  resizeZone(steps: number): void {
    if (!this.#isEditable) return;
    const { event } = this.#planned;
    const { zone: limits } = this.#options;
    this.#nextRadius = resizeRadius(this.#nextRadius, steps, limits);
    if (event?.zone) {
      const zone = { ...event.zone, radius: this.#nextRadius };
      this.#setEvent({ ...event, zone });
    } else this.#changed();
  }

  /** Arms a throw, or takes back the one that is armed or made. */
  toggleThrow(): Refusal | null {
    if (!this.#isEditable) return null;
    if (this.#isPlaced) return "plan_ended";
    if (this.#takeBackThrow()) return null;
    if (this.grenadeWait > 0) return "no_grenade";
    if (this.#isFull) return "no_throw_budget";
    this.#isArmed = true;
    this.#armedThrow = undefined;
    return null;
  }

  /**
   * Takes back a throw that is only armed, or else what the plan does about the zone,
   * which then goes on from there. Without that, drops the zone from the slice before if
   * it is still up. If there is none either, takes the throw out of the plan.
   */
  takeBack(): Refusal | null {
    if (!this.#isEditable) return null;
    const { event, zone } = this.#planned;
    if (this.#isArmed) this.#takeBackThrow();
    else if (event) this.#setEvent(null);
    else if (zone) {
      if (this.#isFull) return "no_time_to_drop";
      this.#setEvent({ tick: this.#frames.length, zone: null });
    } else this.#takeBackThrow();
    return null;
  }

  /** Shows the trails of the others, or hides them. Works in every phase. */
  toggleTrails(): void {
    this.#showsTrails = !this.#showsTrails;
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
      this.#step(poll());
    }
  }

  /**
   * Clears the whole plan, with its zone and throw, and puts the ghost back at the
   * start of the slice.
   */
  rewind(): void {
    if (!this.#isEditable) return;
    this.#startSlice(this.#start);
    this.#listener.onPlanChange?.();
  }

  /** Locks the plan and hands it to the driver. */
  commit(): void {
    if (!this.#isEditable) return;
    this.#isArmed = false;
    this.isLocked = true;
    this.#listener.onCommit(this.plan);
  }

  /** Watches the last played slice, from its start. Keeps the plan. */
  replay(): void {
    if (!this.#played) return;
    this.#replayTurn = { yaw: 0, pitch: 0 };
    this.#enter(this.#phase === "planning" ? "replay" : this.#phase);
  }

  /** Goes back to planning. Returns whether there was a replay to end. */
  endReplay(): boolean {
    if (this.#phase !== "replay") return false;
    this.#enter("planning");
    return true;
  }

  /** Whether the user can change the plan right now. */
  get #isEditable(): boolean {
    return this.#phase === "planning" && !this.isLocked;
  }

  get #watched(): PlayedSlice | null {
    return this.#phase === "planning" ? null : this.#played;
  }

  /** Where the ghost stands and looks after all frames so far. */
  get #ghost(): Pose {
    const { path } = this.#planned;
    return path[path.length - 1];
  }

  get #isFull(): boolean {
    return this.#frames.length >= this.ticksPerSlice;
  }

  /** Whether the plan has placed a zone, after which it does nothing more. */
  get #isPlaced(): boolean {
    return (this.#planned.event?.zone ?? null) !== null;
  }

  #enter(phase: Phase): void {
    this.#phase = phase;
    this.#clock = 0;
    this.#previousGhost = this.#ghost;
  }

  #startSlice(start: SliceStart): void {
    this.#start = start;
    this.#ghostState = start.bytes;
    this.#frames = [];
    const { pose } = start.state.players[this.player];
    this.#view = { yaw: pose.yaw, pitch: pose.pitch };
    this.#isArmed = false;
    this.#armedThrow = undefined;
    this.#plannedZone = undefined;
    this.#nextZone = undefined;
    this.isLocked = false;
    this.#planned = {
      index: start.state.sliceIndex,
      start: start.state,
      path: [pose],
      kinds: [],
      bursts: [],
      burst: this.#sim.burst(start.bytes, this.player, encodePlan([])),
      event: null,
      zones: [],
      zone: null,
      isZoneLive: false,
      grenade: null,
    };
    this.#append([]);
    this.#enter("planning");
  }

  /** The turn from the view of the ghost to that of the hand. */
  get #turnToView(): Turn {
    const { yaw, pitch } = this.#ghost;
    return {
      yaw: Math.round(yawBetween(yaw, wrapYaw(this.#view.yaw))),
      pitch: Math.round(this.#view.pitch - pitch),
    };
  }

  /** The point under the crosshair. */
  get #aimedPoint(): Vec3 {
    return this.#sim.aim(this.#ghostState, this.player, this.#turnToView);
  }

  /** The armed throw, from where the ghost stands and by the view on screen. */
  #aimedThrow(): ThrowPath | null {
    if (!this.#isArmed || this.#isFull) return null;
    const frames = [...this.#frames, this.#nextFrame(IDLE, true)];
    return this.#throwOf(frames);
  }

  /** Where the throw in `frames` goes, which are the plan from its start. */
  #throwOf(frames: readonly Frame[]): ThrowPath {
    const plan = encodePlan(frames, this.#planned.event);
    return this.#sim.grenadePath(this.#start.bytes, this.player, plan);
  }

  #makeThrow(): Refusal | null {
    const grenade = this.armedThrow;
    if (!grenade) return "no_throw_budget";
    this.#isArmed = false;
    this.#planned.grenade = grenade;
    this.#spendTick(IDLE, true);
    return null;
  }

  /** Returns whether there was a throw to take back. */
  #takeBackThrow(): boolean {
    if (this.#isArmed) {
      this.#isArmed = false;
      this.#armedThrow = undefined;
      return true;
    }
    if (!this.#planned.grenade) return false;
    this.#planned.grenade = null;
    const { path, event } = this.#planned;
    const index = this.#frames.findIndex(({ throws }) => throws);
    const { yaw, pitch } = this.#frames[index];
    if (!path[index].grounded) {
      const frame = { ...this.#frames[index], throws: false };
      this.#replan(this.#frames.with(index, frame));
      return true;
    }
    // The tick goes with the throw, and its turn to the next one.
    if (event && event.tick > index) {
      this.#planned.event = { ...event, tick: event.tick - 1 };
    }
    const frames = this.#frames.toSpliced(index, 1);
    const next = frames[index];
    if (next) {
      const turned = wrapYaw(yaw + next.yaw);
      frames[index] = {
        ...next,
        yaw: yawBetween(0, turned),
        pitch: pitch + next.pitch,
      };
    }
    this.#replan(frames);
    return true;
  }

  /** Changes what the plan does about the zone. The way of the ghost stays the same. */
  #setEvent(event: ZoneEvent | null): void {
    this.#planned.event = event;
    const drawn = this.#previousGhost;
    this.#replan(this.#frames);
    this.#previousGhost = drawn;
  }

  /** The view or the plan is not what it was. */
  #changed(): void {
    this.#forget();
    this.#listener.onPlanChange?.();
  }

  /** Has everything that depends on the view worked out again. */
  #forget(): void {
    this.#plannedZone = undefined;
    this.#nextZone = undefined;
    this.#armedThrow = undefined;
  }

  #findPlannedZone(): ShownZone | null {
    const { event, zone, isZoneLive } = this.#planned;
    if (!zone) return null;
    const { age, armTicks } = zone;
    const state = event ? this.#stateBeforeZone : this.#ghostState;
    return {
      ...zone,
      live: isZoneLive,
      isHeld: !event,
      armed: event ? null : age / armTicks,
      arming: this.#sim.arming(state, this.player, zone),
    };
  }

  #findNextZone(): NextZone | null {
    const { event } = this.#planned;
    // A click moves the zone that ends the plan.
    const tick = event?.zone ? event.tick : this.#frames.length;
    if (tick >= this.ticksPerSlice) return null;
    const radius = this.#nextRadius;
    const zone = { anchor: this.#aimedPoint, radius };
    const state = event?.zone ? this.#stateBeforeZone : this.#ghostState;
    const arming = this.#sim.arming(state, this.player, zone);
    const isInTime = tick + arming.ticks < this.ticksPerSlice;
    return { radius, arming, isInTime };
  }

  #step(controls: Controls): void {
    if (this.isLocked || this.#isFull) return;
    // A slice that starts in mid-air stays frozen until the first input.
    const isFalling = !this.#ghost.grounded && this.#frames.length > 0;
    if (this.#isPlaced) {
      // Whoever placed it in the air still comes down.
      if (isFalling) this.#spendTick(IDLE);
    } else if (isFalling || spendsTime(controls)) {
      this.#spendTick(controls);
    }
  }

  /** The next frame, which turns to where the hand looks. */
  #nextFrame({ forward, strafe, jump }: Controls, throws = false): Frame {
    return { forward, strafe, jump, throws, ...this.#turnToView };
  }

  #spendTick(controls: Controls, throws = false): void {
    this.#append([this.#nextFrame(controls, throws)]);
    this.#changed();
  }

  /** Adds frames to the plan. An `event` happens before them. */
  #append(frames: readonly Frame[], event: ZoneEvent | null = null): void {
    const plan = encodePlan(frames, event && { ...event, tick: 0 });
    const preview = this.#sim.preview(this.#ghostState, this.player, plan);
    const { path, kinds, bursts, zones } = this.#planned;
    for (const [i, { players }] of decodeTrace(preview.trace).entries()) {
      kinds.push(frameKind(frames[i], this.#ghost.grounded));
      path.push(players[0].pose);
      bursts.push(players[0].isBurst);
      zones.push(zoneStateOf(players[0]));
    }
    this.#frames.push(...frames);
    this.#ghostState = preview.state;
    this.#planned.zone = decodeState(preview.state).players[this.player].zone;
    this.#planned.isZoneLive = preview.zoneLive;
    this.#planned.burst = this.#sim.burst(
      this.#start.bytes,
      this.player,
      encodePlan(this.#frames, this.#planned.event),
    );
  }

  /**
   * Walks the ghost again from the start. A frame less in the middle can change which
   * of the later ones are burst frames.
   */
  #replan(frames: readonly Frame[]): void {
    const { path } = this.#planned;
    this.#ghostState = this.#start.bytes;
    this.#frames = [];
    this.#planned.path = [path[0]];
    this.#planned.kinds = [];
    this.#planned.bursts = [];
    this.#planned.zones = [];
    const { event } = this.#planned;
    this.#append(frames.slice(0, event?.tick));
    this.#stateBeforeZone = this.#ghostState;
    if (event) this.#append(frames.slice(event.tick), event);
    if (this.#planned.grenade) this.#planned.grenade = this.#throwOf(frames);
    this.#previousGhost = this.#ghost;
    this.#changed();
  }
}

/** The zone of a player in a tick. */
function zoneStateOf({ isWatching, armProgress }: TracePlayer): ZoneState {
  if (!isWatching) return "none";
  return armProgress === ARMED ? "armed" : "arming";
}

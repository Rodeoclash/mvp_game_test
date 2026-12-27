import type { Burst, Sim } from "../sim";
import {
  decodeState,
  decodeTrace,
  encodePlan,
  type Frame,
  type Grenade,
  IDLE_FRAME,
  MAX_FRAME_TURN,
  MAX_PITCH,
  type Pose,
  type State,
  type Tick,
  type Turn,
  type Vec3,
  type Zone,
} from "../wire";
import {
  appendFrame,
  type Controls,
  changePower,
  clampTurn,
  isMove,
  resizeRadius,
  shortestYaw,
  type TickKind,
  takeTurn,
  tickKind,
  withoutThrow,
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

// The power of the first throw, in percent. In the middle, so that the wheel shows
// what it does either way.
const FIRST_POWER = 70;

export type Phase = "planning" | "action" | "replay";

/** Why a zone was not placed or resized, or a throw not armed or made. */
export type Refusal =
  | "no_surface"
  | "no_budget"
  | "no_zone"
  | "no_previous"
  | "not_visible"
  | "no_grenade"
  | "no_throw_budget";

export interface SessionOptions {
  /** The index of the user among the players. */
  player: number;
  tickRate: number;
  playbackSpeed: number;
  /** Metres. */
  zone: { minRadius: number; maxRadius: number; resizeStep: number };
  /** Percent by which one step of the wheel changes the power of a throw. */
  powerStep: number;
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
export interface PlannedThrow {
  /** In percent of the highest speed. */
  power: number;
  path: readonly Vec3[];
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
  zone: Zone | null;
  /** The throw that the plan makes. One that is only armed is not here. */
  grenade: PlannedThrow | null;
  /** Ticks at the end that the zone and the throw take from the plan. */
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

  // Where the ghost stands and looks after all frames so far.
  #ghost!: Pose;
  // The ghost before the latest tick, to draw it moving between ticks.
  #previousGhost!: Pose;
  // The turn cap before the latest tick.
  #previousTurnCap!: number;
  // Whether the latest tick walked or jumped, so that turns take time.
  #isMoving = false;
  // The turn of the hand that no frame carries yet.
  #pendingTurn!: Turn;
  // What a throw has already turned of what the coming tick can.
  #tickTurn!: Turn;
  // The power of the throw that is armed, which follows the view until it is made.
  #armedPower: number | null = null;
  #lastPower = FIRST_POWER;
  // The armed throw, or `undefined` until someone asks again.
  #armedThrow: PlannedThrow | null | undefined;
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
    const frames = [...this.#frames];
    for (const frame of this.#owedFrames) appendFrame(frames, frame);
    return encodePlan(frames, this.#planned.zone);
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
   * the hand ahead of the ghost. If the ghost moves, that is by at most what one
   * tick can turn.
   */
  get pose(): Pose {
    if (this.#phase !== "planning") return poseAt(this.slice.path, this.#clock);
    const ghost = this.#ghost;
    const pose = interpolate(this.#previousGhost, ghost, this.#clock);
    if (this.#isStanding) {
      pose.yaw = wrapYaw(ghost.yaw + this.#pendingTurn.yaw);
      pose.pitch = ghost.pitch + this.#pendingTurn.pitch;
      return pose;
    }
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
   * The largest turn of the next tick, in centidegrees, for a ghost that is not
   * standing. It is larger in a burst.
   */
  get turnCap(): number {
    const { turnCap, standingTurnCap } = this.#planned.burst;
    const cap = this.#isMoving ? turnCap : (standingTurnCap ?? turnCap);
    return Math.min(cap, MAX_FRAME_TURN);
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
    // One with a long fuse can still be live after the wait.
    return last ? Math.max(1, last.wait) : 0;
  }

  /** The throw that is armed, as it would go right now. */
  get armedThrow(): PlannedThrow | null {
    if (!this.#isEditable) return null;
    if (this.#armedThrow === undefined) this.#armedThrow = this.#aimedThrow();
    return this.#armedThrow;
  }

  /** The power of the throw that is armed, in percent, or `null` for none. */
  get armedPower(): number | null {
    return this.#isEditable ? this.#armedPower : null;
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
   * Turns the view, in centidegrees. That is free for a ghost that stands on the
   * ground. Otherwise each tick takes its share of the turn.
   */
  turn(yaw: number, pitch: number): void {
    if (!this.#isEditable || !this.#canTurn) return;
    const pending = this.#pendingTurn;
    const { pitch: from } = this.#ghost;
    const to = from + pending.pitch + pitch;
    this.#pendingTurn = {
      yaw: pending.yaw + yaw,
      pitch: Math.max(-MAX_PITCH, Math.min(MAX_PITCH, to)) - from,
    };
    this.#changed();
  }

  /**
   * Makes the throw at this point of the plan if one is armed. Otherwise puts the
   * zone on the point of the level under the crosshair. A zone that is already
   * there moves and keeps its size; a new one starts at the smallest.
   */
  place(): Refusal | null {
    if (!this.#isEditable) return null;
    if (this.#armedPower !== null) return this.#makeThrow();
    const anchor = this.#aim(this.#ghostState, this.#ghost);
    if (!anchor) return "no_surface";
    const radius = this.#planned.zone?.radius ?? this.#options.zone.minRadius;
    return this.#setZone({ anchor, radius });
  }

  /**
   * Gives an armed throw more power by `steps`, or grows the zone if none is
   * armed. Negative ones do the opposite.
   */
  adjust(steps: number): Refusal | null {
    if (!this.#isEditable) return null;
    if (this.#armedPower !== null) {
      const { powerStep } = this.#options;
      this.#armedPower = changePower(this.#armedPower, steps, powerStep);
      this.#lastPower = this.#armedPower;
      this.#armedThrow = undefined;
      return null;
    }
    const { zone } = this.#planned;
    if (!zone) return "no_zone";
    const radius = resizeRadius(zone.radius, steps, this.#options.zone);
    return this.#setZone({ anchor: zone.anchor, radius });
  }

  /** Brings back the zone of the slice before, if its anchor is visible. */
  reuseZone(): Refusal | null {
    if (!this.#isEditable) return null;
    const zone = this.#played?.zone;
    if (!zone) return "no_previous";
    if (!this.#canZone(zone.radius)) return "no_budget";
    return this.#isLive(zone) ? this.#setZone(zone) : "not_visible";
  }

  /** Arms a throw, or takes back the one that is armed or made. */
  toggleThrow(): Refusal | null {
    if (!this.#isEditable || this.#takeBackThrow()) return null;
    if (this.grenadeWait > 0) return "no_grenade";
    if (!this.#canThrow) return "no_throw_budget";
    this.#arm(this.#lastPower);
    return null;
  }

  /** Takes the throw out of the plan, or the zone if there is no throw. */
  removeAction(): void {
    if (!this.#isEditable || this.#takeBackThrow()) return;
    this.#planned.zone = null;
    this.#reservationChanged();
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
    // Ends the plan with the view that the player sees.
    this.#append(this.#owedFrames);
    this.#pendingTurn = { yaw: 0, pitch: 0 };
    this.#arm(null);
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

  /** Whether turns are free right now. */
  get #isStanding(): boolean {
    return this.#ghost.grounded && !this.#isMoving;
  }

  get #ticksUsed(): number {
    return this.#planned.kinds.length;
  }

  /** A turn or a throw needs a tick to come after it, which can be reserved. */
  get #canTurn(): boolean {
    return this.#ticksUsed < this.ticksPerSlice;
  }

  get #canThrow(): boolean {
    return this.#canTurn && this.#fits(this.#reservedWith(true));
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
    this.#ghost = start.state.players[this.player].pose;
    this.#frames = [];
    this.#isMoving = false;
    this.#pendingTurn = { yaw: 0, pitch: 0 };
    this.#tickTurn = { yaw: 0, pitch: 0 };
    this.#armedPower = null;
    this.#armedThrow = undefined;
    this.#zoneLive = null;
    this.isLocked = false;
    this.#planned = {
      index: start.state.sliceIndex,
      start: start.state,
      path: [this.#ghost],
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

  /** The armed throw, from where the ghost stands and along the view on screen. */
  #aimedThrow(): PlannedThrow | null {
    const power = this.#armedPower;
    if (power === null || !this.#canThrow) return null;
    const frames = [...this.#frames];
    appendFrame(frames, { ...IDLE_FRAME, ...this.#owedTurn, power });
    return { power, path: this.#pathOf(frames) };
  }

  /** Where the grenade goes that a plan of `frames` throws. */
  #pathOf(frames: readonly Frame[]): Vec3[] {
    const plan = encodePlan(frames, this.#planned.zone);
    return this.#sim.grenadePath(this.#start.bytes, this.player, plan);
  }

  #makeThrow(): Refusal | null {
    const grenade = this.armedThrow;
    if (!grenade) return "no_throw_budget";
    const turn = this.#takeOwedTurn();
    this.#append([{ ...IDLE_FRAME, ...turn, power: grenade.power }]);
    if (!this.#isStanding) {
      this.#tickTurn.yaw += turn.yaw;
      this.#tickTurn.pitch += turn.pitch;
    }
    this.#planned.grenade = grenade;
    this.#arm(null);
    this.#reservationChanged();
    return null;
  }

  /** Returns whether there was a throw to take back. */
  #takeBackThrow(): boolean {
    if (this.#armedPower !== null) {
      this.#arm(null);
      return true;
    }
    if (!this.#planned.grenade) return false;
    this.#planned.grenade = null;
    this.#frames = withoutThrow(this.#frames);
    this.#reservationChanged();
    return true;
  }

  #arm(power: number | null): void {
    this.#armedPower = power;
    this.#armedThrow = undefined;
  }

  #setZone(zone: Zone): Refusal | null {
    if (!this.#canZone(zone.radius)) return "no_budget";
    this.#planned.zone = zone;
    this.#reservationChanged();
    return null;
  }

  /** Whether there is time left for a zone of this size. */
  #canZone(radius: number): boolean {
    const hasThrow = this.#planned.grenade !== null;
    return this.#fits(this.#reservedWith(hasThrow, radius));
  }

  /** The ticks that a plan reserves with a throw or not, and a zone if any. */
  #reservedWith(
    hasThrow: boolean,
    radius = this.#planned.zone?.radius,
  ): number {
    const zone = radius === undefined ? 0 : this.#sim.zoneReservedTicks(radius);
    return zone + (hasThrow ? this.#sim.grenadeReservedTicks() : 0);
  }

  #reservationChanged(): void {
    const { grenade } = this.#planned;
    this.#planned.reserved = this.#reservedWith(grenade !== null);
    this.#updateBurst();
    this.#changed();
  }

  /** The view or the plan is not what it was. */
  #changed(): void {
    this.#zoneLive = null;
    this.#armedThrow = undefined;
    this.#listener.onPlanChange?.();
  }

  /** Asks the simulation again, after a change of the plan. */
  #updateBurst(): void {
    const plan = encodePlan(this.#frames, this.#planned.zone);
    this.#planned.burst = this.#sim.burst(this.#start.bytes, this.player, plan);
  }

  /** Whether a reservation leaves room for the ticks so far. */
  #fits(reserved: number): boolean {
    return this.#ticksUsed + reserved <= this.ticksPerSlice;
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
    if (this.isLocked) return;
    const isMoving = isMove(controls);
    // A slice that starts in mid-air stays frozen until the first input.
    const isFalling = !this.#ghost.grounded && this.#ticksUsed > 0;
    const hasTime = this.#fits(this.#planned.reserved + 1);
    if (hasTime && (isMoving || controls.wait || isFalling)) {
      this.#spendTick(controls, isMoving);
    } else if (this.#isMoving) {
      // From here on, the view goes all the way to where the hand is.
      this.#isMoving = false;
      this.#changed();
    }
  }

  /** The turn that brings the ghost to the view on screen, in whole units. */
  get #owedTurn(): Turn {
    const { yaw, pitch } = this.#pendingTurn;
    if (!this.#canTurn) return { yaw: 0, pitch: 0 };
    if (this.#isStanding) {
      return { yaw: Math.trunc(shortestYaw(yaw)), pitch: Math.trunc(pitch) };
    }
    const cap = this.turnCap;
    const { yaw: usedYaw, pitch: usedPitch } = this.#tickTurn;
    const all = { yaw: usedYaw + yaw, pitch: usedPitch + pitch };
    const [total] = takeTurn(all, cap);
    const rest = { yaw: total.yaw - usedYaw, pitch: total.pitch - usedPitch };
    // Back from what a throw has turned, it can be more than one frame may.
    return takeTurn(rest, cap)[0];
  }

  /** Hands out the owed turn, to be put into a frame. */
  #takeOwedTurn(): Turn {
    const turn = this.#owedTurn;
    const { yaw, pitch } = this.#pendingTurn;
    const rest = { yaw: yaw - turn.yaw, pitch: pitch - turn.pitch };
    if (this.#isStanding) rest.yaw = shortestYaw(rest.yaw);
    this.#pendingTurn = rest;
    return turn;
  }

  /** The frame that brings the ghost to the view on screen, if it needs one. */
  get #owedFrames(): Frame[] {
    return turnFrames(this.#owedTurn);
  }

  /** Adds the frames of one tick to the plan. */
  #spendTick(controls: Controls, isMoving: boolean): void {
    if (!isMoving) this.#isMoving = false;
    const frames: Frame[] = [];
    if (this.#isStanding) {
      // What the ghost turned before it set off was free, and is behind it.
      const { yaw, pitch } = this.#takeOwedTurn();
      frames.push(...turnFrames({ yaw, pitch }));
      this.#previousGhost = {
        ...this.#previousGhost,
        yaw: wrapYaw(this.#ghost.yaw + yaw),
        pitch: this.#ghost.pitch + pitch,
      };
    }
    const { grounded } = this.#ghost;
    this.#isMoving = isMoving;
    if (isMoving) {
      const { forward, strafe, jump } = controls;
      const turn = this.#takeOwedTurn();
      frames.push({ forward, strafe, jump, ...turn, power: 0 });
    } else {
      if (!grounded) frames.push(...turnFrames(this.#takeOwedTurn()));
      frames.push(IDLE_FRAME);
    }
    this.#planned.kinds.push(tickKind(controls, grounded));
    this.#tickTurn = { yaw: 0, pitch: 0 };
    this.#append(frames);
    // No later tick can carry the rest of a turn that outlasts the slice.
    if (!this.#canTurn) this.#pendingTurn = { yaw: 0, pitch: 0 };
    this.#changed();
  }

  /** Adds frames to the plan, at most one of which takes a tick. */
  #append(frames: readonly Frame[]): void {
    if (frames.length === 0) return;
    const plan = encodePlan(frames, this.#planned.zone);
    const preview = this.#sim.preview(this.#ghostState, this.player, plan);
    this.#ghostState = preview.state;
    this.#ghost = decodeState(preview.state).players[this.player].pose;
    for (const { players } of decodeTrace(preview.trace)) {
      this.#planned.path.push(players[0].pose);
      this.#planned.bursts.push(players[0].isBurst);
    }
    for (const frame of frames) appendFrame(this.#frames, frame);
    this.#updateBurst();
  }
}

function turnFrames(turn: Turn): Frame[] {
  const isTurn = turn.yaw !== 0 || turn.pitch !== 0;
  return isTurn ? [{ ...IDLE_FRAME, ...turn }] : [];
}

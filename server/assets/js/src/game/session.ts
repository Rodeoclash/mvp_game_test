import type { AimTicks, Burst, Sim, Trail } from "../sim";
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
  aimedAt,
  type Bodies,
  bodiesAt,
  easeAims,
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

// How far the hand has to turn the view to end a replay, in centidegrees. A hand
// that only rests on the mouse moves it a little all the time.
const REPLAY_ENDING_TURN = 500;

const NO_TRAILS: readonly Trail[] = [];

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
  /** Wall-clock time in which the playback turns a view onto its target. */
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

/** A throw with where it goes: a place for each tick, up to the blast. */
export interface PlannedThrow {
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
  /** How long the zone takes to aim, if there is one. */
  aimTicks: AimTicks | null;
  /** The throw that the plan makes. One that is only armed is not here. */
  grenade: PlannedThrow | null;
  /** Ticks at the end that the zone takes from the plan. */
  reserved: number;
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
  aimTicks: AimTicks;
  /**
   * How far the user has aimed at a target in it, from 0 to 1, which is when the
   * shots begin. `null` while planning.
   */
  aimed: number | null;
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

  // The ghost before the latest tick, to draw it moving between ticks.
  #previousGhost!: Pose;
  // The turn cap before the latest tick.
  #previousTurnCap!: number;
  // The turn of the hand that no frame carries yet.
  #pendingTurn!: Turn;
  // Whether a throw follows the view, until it is made.
  #isArmed = false;
  // The armed throw, or `undefined` until someone asks again.
  #armedThrow: PlannedThrow | null | undefined;
  // Whether the planned zone is live, or `null` until someone asks again.
  #zoneLive: boolean | null = null;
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
    const ticks = easeAims(traced, aimEaseSeconds * tickRate * playbackSpeed);
    const { state: start } = this.#start;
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
      state: decodeState(state),
      velocities: finalVelocities(snapshots, tickRate),
    });
    this.#enter("action");
  }

  /** The plan so far, encoded, as committing it now would leave it. */
  get plan(): Uint8Array {
    const frames = [...this.#frames, ...this.#owedFrames];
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
   * the hand ahead of the ghost, by at most what one tick can turn. In the
   * playback, it follows the aim.
   */
  get pose(): Pose {
    const watched = this.#watched;
    if (watched) return poseAt(watched.views, this.#clock);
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
  get armedThrow(): PlannedThrow | null {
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

  /** The zone of the slice on screen. */
  get zone(): ShownZone | null {
    const { zone, aimTicks } = this.slice;
    if (!zone || !aimTicks) return null;
    const watched = this.#watched;
    if (!watched) {
      return { ...zone, aimTicks, live: this.#isPlannedZoneLive, aimed: null };
    }
    const { ticks } = watched;
    const { zoneLive } = ticks[Math.floor(this.#clock)].players[this.player];
    const aimed = aimedAt(ticks, this.player, this.#clock);
    return { ...zone, aimTicks, live: zoneLive, aimed };
  }

  /**
   * Turns the view, in centidegrees. On the spot this spends a tick for each
   * full turn cap, however long the hand takes. Anything less waits for the
   * next tick spent for any reason. In a replay, a turn that is large enough to be
   * meant ends it, and does not count for the plan.
   */
  turn(yaw: number, pitch: number): void {
    if (this.#phase === "replay") {
      this.#replayTurn.yaw += yaw;
      this.#replayTurn.pitch += pitch;
      const { yaw: across, pitch: up } = this.#replayTurn;
      if (Math.hypot(across, up) >= REPLAY_ENDING_TURN) this.endReplay();
      return;
    }
    if (!this.#isEditable || this.#isFull) return;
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
   * Makes the throw at this point of the plan if one is armed, which spends a
   * tick. Otherwise puts the zone on the point of the level under the crosshair. A
   * zone that is already there moves and keeps its size; a new one starts at the
   * smallest.
   */
  place(): Refusal | null {
    if (!this.#isEditable) return null;
    if (this.#isArmed) return this.#makeThrow();
    const anchor = this.#aim(this.#ghostState, this.#ghost);
    if (!anchor) return "no_surface";
    const radius = this.#planned.zone?.radius ?? this.#options.zone.minRadius;
    return this.#setZone({ anchor, radius });
  }

  /** Grows the zone by `steps`, or shrinks it if they are negative. */
  resizeZone(steps: number): Refusal | null {
    if (!this.#isEditable) return null;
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
    if (!this.#fits(this.#sim.zoneReservedTicks(zone.radius))) {
      return "no_budget";
    }
    return this.#isLive(zone) ? this.#setZone(zone) : "not_visible";
  }

  /** Arms a throw, or takes back the one that is armed or made. */
  toggleThrow(): Refusal | null {
    if (!this.#isEditable || this.#takeBackThrow()) return null;
    if (this.grenadeWait > 0) return "no_grenade";
    if (this.#isFull) return "no_throw_budget";
    this.#isArmed = true;
    this.#armedThrow = undefined;
    return null;
  }

  /** Takes the throw out of the plan, or the zone if there is no throw. */
  removeAction(): void {
    if (!this.#isEditable || this.#takeBackThrow()) return;
    this.#reserve(null, 0);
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
    if (this.#owesTurn) this.#spendTick(IDLE);
    this.#pendingTurn = { yaw: 0, pitch: 0 };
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
    this.#isArmed = false;
    this.#armedThrow = undefined;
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
      aimTicks: null,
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

  /** The armed throw, from where the ghost stands and by the view on screen. */
  #aimedThrow(): PlannedThrow | null {
    // The frame of the throw carries the turn that is on screen.
    if (!this.#isArmed || this.#isFull) return null;
    const frames = [...this.#frames, this.#nextFrame(IDLE, true)[0]];
    const plan = encodePlan(frames, this.#planned.zone);
    const path = this.#sim.grenadePath(this.#start.bytes, this.player, plan);
    return { path };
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
    const { path, kinds } = this.#planned;
    const index = this.#frames.findIndex(({ throws }) => throws);
    const frame = this.#frames[index];
    const { grounded } = path[index];
    // The tick goes with the throw, unless it did something else as well.
    const isEmpty = grounded && frame.yaw === 0 && frame.pitch === 0;
    this.#replan(
      this.#frames.toSpliced(
        index,
        1,
        ...(isEmpty ? [] : [{ ...frame, throws: false }]),
      ),
      kinds.toSpliced(index, 1, ...(isEmpty ? [] : [tickKind(IDLE, grounded)])),
    );
    return true;
  }

  #setZone(zone: Zone): Refusal | null {
    const reserved = this.#sim.zoneReservedTicks(zone.radius);
    if (!this.#fits(reserved)) return "no_budget";
    this.#reserve(zone, reserved);
    return null;
  }

  #reserve(zone: Zone | null, reserved: number): void {
    this.#planned.zone = zone;
    this.#planned.aimTicks = zone && this.#sim.aimTicks(zone.radius);
    this.#planned.reserved = reserved;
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
    const isFalling = !this.#ghost.grounded && this.#frames.length > 0;
    if (isFalling || spendsTime(controls) || this.#owesFullTurn) {
      this.#spendTick(controls);
    }
  }

  /** Whether the next tick would turn the ghost. */
  get #owesTurn(): boolean {
    const [{ yaw, pitch }] = takeTurn(this.#pendingTurn, this.turnCap);
    return yaw !== 0 || pitch !== 0;
  }

  get #owesFullTurn(): boolean {
    const { yaw, pitch } = this.#pendingTurn;
    // With a tiny cap, a tick can round down to no turn at all.
    return Math.hypot(yaw, pitch) >= this.turnCap && this.#owesTurn;
  }

  /** The frame that brings the ghost to the view on screen, if it needs one. */
  get #owedFrames(): Frame[] {
    return this.#owesTurn ? [this.#nextFrame(IDLE)[0]] : [];
  }

  /** The next frame, with as much of the pending turn as fits, and the rest. */
  #nextFrame(controls: Controls, throws = false): [Frame, Turn] {
    const { forward, strafe, jump } = controls;
    const [turn, rest] = takeTurn(this.#pendingTurn, this.turnCap);
    return [{ forward, strafe, jump, throws, ...turn }, rest];
  }

  #spendTick(controls: Controls, throws = false): void {
    const [frame, rest] = this.#nextFrame(controls, throws);
    const { grounded } = this.#ghost;
    const kind = throws ? "throwing" : tickKind(controls, grounded);
    this.#append([frame], [kind]);
    // No later tick can carry the rest of a turn that outlasts the budget.
    this.#pendingTurn = this.#isFull ? { yaw: 0, pitch: 0 } : rest;
    this.#changed();
  }

  /** Adds frames to the plan. `kinds` says what each of them is. */
  #append(frames: readonly Frame[], kinds: readonly TickKind[]): void {
    const plan = encodePlan(frames, this.#planned.zone);
    const preview = this.#sim.preview(this.#ghostState, this.player, plan);
    for (const { players } of decodeTrace(preview.trace)) {
      this.#planned.path.push(players[0].pose);
      this.#planned.bursts.push(players[0].isBurst);
    }
    this.#planned.kinds.push(...kinds);
    this.#frames.push(...frames);
    this.#ghostState = preview.state;
    this.#updateBurst();
  }

  /**
   * Walks the ghost again from the start, with other frames. A frame less in the
   * middle can change which of the later ones are burst frames.
   */
  #replan(frames: readonly Frame[], kinds: readonly TickKind[]): void {
    const { path } = this.#planned;
    this.#ghostState = this.#start.bytes;
    this.#frames = [];
    this.#planned.path = [path[0]];
    this.#planned.kinds = [];
    this.#planned.bursts = [];
    this.#append(frames, kinds);
    this.#previousGhost = this.#ghost;
    this.#previousTurnCap = this.turnCap;
    this.#changed();
  }
}

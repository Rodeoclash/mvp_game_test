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
  type Watch,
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
import {
  lower,
  raise,
  watchesFrom,
  watchThatIsUp,
  withoutTick,
} from "./watches";

// After a stall, such as a hidden tab, drop the time that was missed.
const MAX_CATCH_UP_SECONDS = 0.25;

// How far the hand has to turn the view to end a replay, in centidegrees. A hand
// that only rests on the mouse moves it a little all the time.
const REPLAY_ENDING_TURN = 500;

const NO_TRAILS: readonly Trail[] = [];

export type Phase = "planning" | "action" | "replay";

/** Why something was not done to a zone, or a throw not armed or made. */
export type Refusal =
  | "no_surface"
  | "no_time"
  | "too_many_zones"
  | "nothing_up"
  | "kept_size"
  | "nothing_to_keep"
  | "not_at_start"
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
  /** For each tick of `kinds`, whether a zone was live, or for each tick as played. */
  lives: boolean[];
  /** What the plan leaves of the banked time, and what it banks. */
  burst: Burst;
  /** When a zone is up, in order. The same array for as long as that is the same. */
  watches: readonly Watch[];
  /** The throw that the plan makes. One that is only armed is not here. */
  grenade: PlannedThrow | null;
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

export interface SettlingWatch extends Watch {
  settledAt: number;
}

/** A zone to draw. `live` is what the simulation says about it. */
export interface ShownZone extends Zone {
  live: boolean;
  /** Ticks for which it has been live. */
  age: number;
  /** How long it takes to aim at that age. */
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
  #nextRadius: number;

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
  // The zone that is up in the plan, or `undefined` until someone asks again.
  #plannedZone: ShownZone | null | undefined;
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
    const ticks = easeAims(traced, aimEaseSeconds * tickRate * playbackSpeed);
    const { state: start } = this.#start;
    const snapshots = [start, ...ticks];
    const poseOf = ({ players }: State | Tick) => players[this.player].pose;
    this.#played = {
      ...this.#planned,
      path: [start, ...traced].map(poseOf),
      lives: traced.map(({ players }) => players[this.player].zoneLive),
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
    return encodePlan(frames, this.#planned.watches);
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

  /** The zone that is up right now, at this point of the slice on screen. */
  get zone(): ShownZone | null {
    const watched = this.#watched;
    if (!watched) {
      if (this.#plannedZone === undefined) {
        this.#plannedZone = this.#findPlannedZone();
      }
      return this.#plannedZone;
    }
    const tick = Math.floor(this.#clock);
    const watch = watched.watches.find(
      ({ start, end }) => start <= tick && tick < end,
    );
    if (!watch) return null;
    const aimed = aimedAt(watched.ticks, this.player, this.#clock);
    return this.#show(watch, tick, watched.lives[tick], aimed);
  }

  /** The radius of the next zone that is raised. */
  get nextRadius(): number {
    return this.#nextRadius;
  }

  /** How long the next zone that is raised takes to aim at first. */
  get nextAimTicks(): AimTicks {
    return this.#sim.aimTicks(this.#nextRadius, 0);
  }

  /**
   * The watches of the slice on screen, with the tick from which each is settled, which
   * is its end if it never is. Takes a zone to stay in sight for the time that is not
   * spent yet.
   */
  get settlingWatches(): readonly SettlingWatch[] {
    const { watches, lives } = this.slice;
    return watches.map((watch) => {
      const { settleTicks } = this.#sim.aimTicks(watch.zone.radius, 0);
      if (settleTicks === 0) return { ...watch, settledAt: watch.end };
      let settledAt = watch.start;
      for (
        let age = this.#ageAtStart(watch);
        age < settleTicks && settledAt < watch.end;
        settledAt++
      ) {
        age += Number(lives[settledAt] ?? true);
      }
      return { ...watch, settledAt };
    });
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
   * tick. Otherwise raises the zone here, on the point of the level under the
   * crosshair. One that is up already is lowered.
   */
  place(): Refusal | null {
    if (!this.#isEditable) return null;
    if (this.#isArmed) return this.#makeThrow();
    if (this.#isFull) return "no_time";
    const anchor = this.#aim(this.#ghostState, this.#ghost);
    if (!anchor) return "no_surface";
    const zone = { anchor, radius: this.#nextRadius };
    const { watches } = this.#planned;
    const raised = raise(
      watches,
      zone,
      this.#frames.length,
      this.ticksPerSlice,
    );
    if (!raised) return "too_many_zones";
    this.#setWatches(raised);
    return null;
  }

  /**
   * Grows the zone that is up by `steps`, or shrinks it if they are negative. The next
   * one is as large. Without one that is up, this is about the next one only.
   */
  resizeZone(steps: number): Refusal | null {
    if (!this.#isEditable) return null;
    const up = this.#watchThatIsUp;
    if (up?.isKept) return "kept_size";
    this.#nextRadius = resizeRadius(
      this.#nextRadius,
      steps,
      this.#options.zone,
    );
    if (!up) return null;
    const zone = { ...up.zone, radius: this.#nextRadius };
    this.#setWatches([...this.#planned.watches.slice(0, -1), { ...up, zone }]);
    return null;
  }

  /**
   * Goes on with the zone that was up as the slice before ended. Only before any time
   * of the plan is spent.
   */
  keepZone(): Refusal | null {
    if (!this.#isEditable) return null;
    const { watch } = this.#start.state.players[this.player];
    if (!watch) return "nothing_to_keep";
    if (this.#frames.length > 0) return "not_at_start";
    const { zone } = watch;
    const end = this.ticksPerSlice;
    this.#nextRadius = zone.radius;
    this.#setWatches([{ zone, start: 0, end, isKept: true }]);
    return null;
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

  /**
   * Takes the throw out of the plan. If there is none, lowers the zone at this point of
   * the plan.
   */
  takeDown(): Refusal | null {
    if (!this.#isEditable || this.#takeBackThrow()) return null;
    if (!this.#watchThatIsUp) return "nothing_up";
    // It ends with the slice anyway.
    if (this.#isFull) return "no_time";
    this.#setWatches(lower(this.#planned.watches, this.#frames.length));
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
      this.#previousTurnCap = this.turnCap;
      this.#step(poll());
    }
  }

  /**
   * Clears the whole plan, with its zones and throw, and puts the ghost back at the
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
    return this.#frames.length >= this.ticksPerSlice;
  }

  get #watchThatIsUp(): Watch | null {
    return watchThatIsUp(this.#planned.watches, this.ticksPerSlice);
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
    this.#plannedZone = undefined;
    this.isLocked = false;
    this.#planned = {
      index: start.state.sliceIndex,
      start: start.state,
      path: [start.state.players[this.player].pose],
      kinds: [],
      bursts: [],
      lives: [],
      burst: this.#sim.burst(start.bytes, this.player, encodePlan([])),
      watches: [],
      grenade: null,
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
    const plan = encodePlan(frames, this.#planned.watches);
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
    if (isEmpty) {
      const { watches } = this.#planned;
      this.#planned.watches = withoutTick(watches, index, this.ticksPerSlice);
    }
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

  #setWatches(watches: readonly Watch[]): void {
    this.#planned.watches = watches;
    this.#updateBurst();
    this.#changed();
  }

  /** The view or the plan is not what it was. */
  #changed(): void {
    this.#plannedZone = undefined;
    this.#armedThrow = undefined;
    this.#listener.onPlanChange?.();
  }

  /** Asks the simulation again, after a change of the plan. */
  #updateBurst(): void {
    const plan = encodePlan(this.#frames, this.#planned.watches);
    this.#planned.burst = this.#sim.burst(this.#start.bytes, this.player, plan);
  }

  /** The zone that is up for the ghost, with the view on screen. */
  #findPlannedZone(): ShownZone | null {
    const watch = this.#watchThatIsUp;
    if (!watch) return null;
    const tick = this.#frames.length;
    const isKept = watch.isKept || watch.start < tick;
    const plan = encodePlan(this.#owedFrames, [
      { zone: watch.zone, start: 0, end: this.ticksPerSlice, isKept },
    ]);
    const { zoneLive } = this.#sim.preview(this.#ghostState, this.player, plan);
    return this.#show(watch, tick, zoneLive, null);
  }

  #show(
    watch: Watch,
    tick: number,
    live: boolean,
    aimed: number | null,
  ): ShownZone {
    const { zone, start } = watch;
    const lived = this.slice.lives.slice(start, tick).filter(Boolean).length;
    const age = lived + this.#ageAtStart(watch);
    const aimTicks = this.#sim.aimTicks(zone.radius, age);
    return { ...zone, live, age, aimTicks, aimed };
  }

  /** For how many ticks the zone of `watch`, of the slice on screen, was live before. */
  #ageAtStart({ isKept }: Watch): number {
    const { watch } = this.slice.start.players[this.player];
    return isKept && watch ? watch.age : 0;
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
    const watches = watchesFrom(this.#planned.watches, this.#frames.length);
    const plan = encodePlan(frames, watches);
    const preview = this.#sim.preview(this.#ghostState, this.player, plan);
    for (const { players } of decodeTrace(preview.trace)) {
      this.#planned.path.push(players[0].pose);
      this.#planned.bursts.push(players[0].isBurst);
      this.#planned.lives.push(players[0].zoneLive);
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
    this.#planned.lives = [];
    this.#append(frames, kinds);
    this.#previousGhost = this.#ghost;
    this.#previousTurnCap = this.turnCap;
    this.#changed();
  }
}

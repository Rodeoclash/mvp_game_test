// Mirrors sim/src/plan.rs, sim/src/state.rs and sim/src/trace.rs. Change them
// together.

const PLAN_HEADER_BYTES = 3;
const ZONE_VALUES = 4;
const FRAME_BYTES = 8;
const JUMP_FLAG = 1;

const STATE_HEADER_BYTES = 24;
const STATE_PLAYER_BYTES = 37;
const STATE_BULLET_BYTES = 29;
const STATE_GRENADE_BYTES = 43;

const TRACE_HEADER_BYTES = 3;
const TRACE_PLAYER_BYTES = 25;
const TRACE_BULLET_BYTES = 17;
const TRACE_GRENADE_BYTES = 17;
const EVENT_HEADER_BYTES = 14;
const COUNT_BYTES = 4;
const VEC3_BYTES = 12;

const GROUNDED_FLAG = 1;
const ALIVE_FLAG = 2;
const ZONE_LIVE_FLAG = 4;
const BURST_FLAG = 8;

const SHOT = 1;
const HIT = 2;
const IMPACT = 3;
const BLAST = 4;
const BLAST_HIT = 5;

/** The highest power of a throw, in percent. */
export const MAX_POWER = 100;

/** The largest view delta that one frame can hold, in centidegrees. */
export const MAX_FRAME_TURN = 0x7fff;

/** The furthest up or down that a state can look, in centidegrees. */
export const MAX_PITCH = 8900;

/**
 * One step of a player's plan. Turns are in centidegrees. It takes a tick, unless
 * it is instant.
 */
export interface Frame {
  forward: number;
  strafe: number;
  jump: boolean;
  /** Positive turns left. */
  yaw: number;
  /** Positive looks up. */
  pitch: number;
  /**
   * Percent of the highest speed at which it throws a grenade along the view that
   * it leaves, or 0 for no throw.
   */
  power: number;
}

/** A frame that waits for a tick. */
export const IDLE_FRAME: Readonly<Frame> = {
  forward: 0,
  strafe: 0,
  jump: false,
  yaw: 0,
  pitch: 0,
  power: 0,
};

/** Where a player stands (feet) and looks, in metres and centidegrees. */
export interface Pose extends Vec3 {
  yaw: number;
  pitch: number;
  grounded: boolean;
}

/** A place or direction in the world, in metres. Y is up. */
export interface Vec3 {
  x: number;
  y: number;
  z: number;
}

/** A change of view in centidegrees. Positive is left and up. */
export interface Turn {
  yaw: number;
  pitch: number;
}

/** An overwatch zone: a circle around a place in the world. */
export interface Zone {
  anchor: Vec3;
  radius: number;
}

export interface Player {
  pose: Pose;
  health: number;
  alive: boolean;
  frags: number;
  /** Ticks until the player can fire again. */
  cooldown: number;
  /**
   * Ticks left unused in the slice before, to be spent on burst frames. In a
   * previewed state, those that the plan has not spent.
   */
  banked: number;
}

/** A bullet in flight. The `id` tells bullets apart from tick to tick. */
export interface Bullet {
  id: number;
  /** Index of the player who fired it. */
  owner: number;
  pos: Vec3;
}

/** A player has at most one, so the owner tells grenades apart. */
export interface Grenade {
  /** Index of the player who threw it. */
  owner: number;
  pos: Vec3;
  /** Ticks until it goes off. */
  fuse: number;
}

export interface State {
  sliceIndex: number;
  players: Player[];
  /** Frozen until the next slice. `vel` is in metres per second. */
  bullets: (Bullet & { vel: Vec3 })[];
  /**
   * Includes those that have gone off, whose fuse is not positive. Only a player
   * who owns none can throw one. `wait` is how many slices have to end before
   * its owner can.
   */
  grenades: (Grenade & { wait: number })[];
}

export interface TracePlayer {
  pose: Pose;
  health: number;
  alive: boolean;
  zoneLive: boolean;
  /** Whether the player spent a banked tick on this one. */
  isBurst: boolean;
}

/**
 * `owner` fired the bullet or threw the grenade. `point` is the muzzle of a
 * shot, where the bullet ended, or where the grenade went off.
 */
export type TraceEvent = { owner: number; point: Vec3 } & (
  | { kind: "shot"; bullet: number; direction: Vec3 }
  | { kind: "hit"; bullet: number; victim: number; killed: boolean }
  | { kind: "impact"; bullet: number }
  | { kind: "blast" }
  | { kind: "blast_hit"; victim: number; damage: number; killed: boolean }
);

/** Everything at the end of one tick, and what happened during it. */
export interface Tick {
  players: TracePlayer[];
  bullets: Bullet[];
  /** Those that are still to go off. */
  grenades: Grenade[];
  events: TraceEvent[];
}

export function encodePlan(
  frames: readonly Frame[],
  zone: Zone | null = null,
): Uint8Array {
  const framesStart = PLAN_HEADER_BYTES + (zone ? 4 * ZONE_VALUES : 0);
  const bytes = new Uint8Array(framesStart + FRAME_BYTES * frames.length);
  const view = dataView(bytes);
  view.setUint16(0, frames.length, true);
  if (zone) {
    const { anchor, radius } = zone;
    view.setUint8(2, 1);
    for (const [i, value] of [anchor.x, anchor.y, anchor.z, radius].entries()) {
      view.setFloat32(PLAN_HEADER_BYTES + 4 * i, value, true);
    }
  }
  let offset = framesStart;
  for (const frame of frames) {
    view.setInt8(offset, frame.forward);
    view.setInt8(offset + 1, frame.strafe);
    view.setUint8(offset + 2, frame.jump ? JUMP_FLAG : 0);
    view.setUint8(offset + 3, frame.power);
    view.setInt16(offset + 4, frame.yaw, true);
    view.setInt16(offset + 6, frame.pitch, true);
    offset += FRAME_BYTES;
  }
  return bytes;
}

/** Whether a frame takes no tick, as it only turns or throws. */
export function isInstant(frame: Frame): boolean {
  const { forward, strafe, jump, yaw, pitch, power } = frame;
  const isMove = forward !== 0 || strafe !== 0 || jump;
  return !isMove && (yaw !== 0 || pitch !== 0 || power !== 0);
}

export function decodeState(state: Uint8Array): State {
  const view = dataView(state);
  const playerCount = view.getUint8(2);
  const bulletCount = view.getUint32(19, true);
  const grenadeCount = view.getUint8(23);
  const bulletsStart = STATE_HEADER_BYTES + STATE_PLAYER_BYTES * playerCount;
  const grenadesStart = bulletsStart + STATE_BULLET_BYTES * bulletCount;
  return {
    sliceIndex: view.getUint32(3, true),
    players: Array.from({ length: playerCount }, (_, i) => {
      const offset = STATE_HEADER_BYTES + STATE_PLAYER_BYTES * i;
      const flags = view.getUint8(offset + 36);
      return {
        // The vertical velocity sits between the position and the view.
        pose: readPose(view, offset, offset + 16, flags),
        health: view.getUint32(offset + 24, true),
        alive: (flags & ALIVE_FLAG) !== 0,
        frags: view.getInt32(offset + 28, true),
        cooldown: view.getUint16(offset + 32, true),
        banked: view.getUint16(offset + 34, true),
      };
    }),
    bullets: Array.from({ length: bulletCount }, (_, i) => {
      const offset = bulletsStart + STATE_BULLET_BYTES * i;
      return {
        id: view.getUint32(offset, true),
        pos: readVec3(view, offset + 4),
        vel: readVec3(view, offset + 16),
        owner: view.getUint8(offset + 28),
      };
    }),
    grenades: Array.from({ length: grenadeCount }, (_, i) => {
      const offset = grenadesStart + STATE_GRENADE_BYTES * i;
      return {
        owner: view.getUint8(offset),
        pos: readVec3(view, offset + 1),
        // The velocity and the spin sit in between.
        fuse: view.getInt32(offset + 37, true),
        // Whether it is at rest sits in between.
        wait: view.getUint8(offset + 42),
      };
    }),
  };
}

export function decodeTrace(trace: Uint8Array): Tick[] {
  const view = dataView(trace);
  const playerCount = view.getUint8(0);
  const tickCount = view.getUint16(1, true);
  const ticks: Tick[] = [];
  let offset = TRACE_HEADER_BYTES;

  const readCount = () => {
    const count = view.getUint32(offset, true);
    offset += COUNT_BYTES;
    return count;
  };
  const readPlayer = (): TracePlayer => {
    const flags = view.getUint8(offset + 24);
    const player = {
      pose: readPose(view, offset, offset + 12, flags),
      health: view.getUint32(offset + 20, true),
      alive: (flags & ALIVE_FLAG) !== 0,
      zoneLive: (flags & ZONE_LIVE_FLAG) !== 0,
      isBurst: (flags & BURST_FLAG) !== 0,
    };
    offset += TRACE_PLAYER_BYTES;
    return player;
  };
  const readBullet = (): Bullet => {
    const bullet = {
      id: view.getUint32(offset, true),
      owner: view.getUint8(offset + 4),
      pos: readVec3(view, offset + 5),
    };
    offset += TRACE_BULLET_BYTES;
    return bullet;
  };
  const readGrenade = (): Grenade => {
    const grenade = {
      owner: view.getUint8(offset),
      pos: readVec3(view, offset + 1),
      fuse: view.getInt32(offset + 13, true),
    };
    offset += TRACE_GRENADE_BYTES;
    return grenade;
  };
  const readBulletId = () => {
    const id = view.getUint32(offset, true);
    offset += 4;
    return id;
  };
  const readEvent = (): TraceEvent => {
    const kind = view.getUint8(offset);
    const common = {
      owner: view.getUint8(offset + 1),
      point: readVec3(view, offset + 2),
    };
    offset += EVENT_HEADER_BYTES;
    switch (kind) {
      case SHOT: {
        const bullet = readBulletId();
        const direction = readVec3(view, offset);
        offset += VEC3_BYTES;
        return { ...common, kind: "shot", bullet, direction };
      }
      case HIT: {
        const bullet = readBulletId();
        const victim = view.getUint8(offset);
        const killed = view.getUint8(offset + 1) === 1;
        offset += 2;
        return { ...common, kind: "hit", bullet, victim, killed };
      }
      case IMPACT:
        return { ...common, kind: "impact", bullet: readBulletId() };
      case BLAST:
        return { ...common, kind: "blast" };
      case BLAST_HIT: {
        const victim = view.getUint8(offset);
        const damage = view.getUint32(offset + 1, true);
        const killed = view.getUint8(offset + 5) === 1;
        offset += 6;
        return { ...common, kind: "blast_hit", victim, damage, killed };
      }
      default:
        throw new Error(`unknown trace event ${kind}`);
    }
  };

  for (let tick = 0; tick < tickCount; tick++) {
    ticks.push({
      players: Array.from({ length: playerCount }, readPlayer),
      bullets: Array.from({ length: readCount() }, readBullet),
      grenades: Array.from({ length: view.getUint8(offset++) }, readGrenade),
      events: Array.from({ length: readCount() }, readEvent),
    });
  }
  return ticks;
}

function readPose(
  view: DataView,
  position: number,
  angles: number,
  flags: number,
): Pose {
  return {
    ...readVec3(view, position),
    yaw: view.getInt32(angles, true),
    pitch: view.getInt32(angles + 4, true),
    grounded: (flags & GROUNDED_FLAG) !== 0,
  };
}

export function readVec3(view: DataView, offset: number): Vec3 {
  return {
    x: view.getFloat32(offset, true),
    y: view.getFloat32(offset + 4, true),
    z: view.getFloat32(offset + 8, true),
  };
}

export function dataView(bytes: Uint8Array): DataView {
  return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

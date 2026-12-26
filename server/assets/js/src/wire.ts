// Mirrors sim/src/plan.rs, sim/src/state.rs and the trace in sim/src/resolve.rs.
// Change them together.

const PLAN_HEADER_BYTES = 2;
const FRAME_BYTES = 7;
const JUMP_FLAG = 1;

const STATE_HEADER_BYTES = 7;
const STATE_PLAYER_BYTES = 25;

const TRACE_HEADER_BYTES = 3;
const TRACE_RECORD_BYTES = 21;

/** The largest view delta that one frame can hold, in centidegrees. */
export const MAX_FRAME_TURN = 0x7fff;

/** The furthest up or down that a state can look, in centidegrees. */
export const MAX_PITCH = 8900;

/** One player's input for one tick. Turns are in centidegrees. */
export interface Frame {
  forward: number;
  strafe: number;
  jump: boolean;
  /** Positive turns left. */
  yaw: number;
  /** Positive looks up. */
  pitch: number;
}

/** Where a player stands (feet) and looks, in metres and centidegrees. */
export interface Pose {
  x: number;
  y: number;
  z: number;
  yaw: number;
  pitch: number;
  grounded: boolean;
}

export interface State {
  sliceIndex: number;
  players: Pose[];
}

export function encodePlan(frames: readonly Frame[]): Uint8Array {
  const bytes = new Uint8Array(PLAN_HEADER_BYTES + FRAME_BYTES * frames.length);
  const view = new DataView(bytes.buffer);
  view.setUint16(0, frames.length, true);
  let offset = PLAN_HEADER_BYTES;
  for (const frame of frames) {
    view.setInt8(offset, frame.forward);
    view.setInt8(offset + 1, frame.strafe);
    view.setUint8(offset + 2, frame.jump ? JUMP_FLAG : 0);
    view.setInt16(offset + 3, frame.yaw, true);
    view.setInt16(offset + 5, frame.pitch, true);
    offset += FRAME_BYTES;
  }
  return bytes;
}

export function decodeState(state: Uint8Array): State {
  const view = viewOf(state);
  const playerCount = view.getUint8(2);
  const players: Pose[] = [];
  for (let player = 0; player < playerCount; player++) {
    const offset = STATE_HEADER_BYTES + STATE_PLAYER_BYTES * player;
    // The vertical velocity sits between the position and the view.
    players.push(readPose(view, offset, offset + 16));
  }
  return { sliceIndex: view.getUint32(3, true), players };
}

/** The pose of the player at index `player` after each tick of `trace`. */
export function decodeTrace(trace: Uint8Array, player: number): Pose[] {
  const view = viewOf(trace);
  const playerCount = view.getUint8(0);
  const tickCount = view.getUint16(1, true);
  const poses: Pose[] = [];
  for (let tick = 0; tick < tickCount; tick++) {
    const record = tick * playerCount + player;
    const offset = TRACE_HEADER_BYTES + TRACE_RECORD_BYTES * record;
    poses.push(readPose(view, offset, offset + 12));
  }
  return poses;
}

function readPose(view: DataView, position: number, angles: number): Pose {
  return {
    x: view.getFloat32(position, true),
    y: view.getFloat32(position + 4, true),
    z: view.getFloat32(position + 8, true),
    yaw: view.getInt32(angles, true),
    pitch: view.getInt32(angles + 4, true),
    grounded: view.getUint8(angles + 8) === 1,
  };
}

function viewOf(bytes: Uint8Array): DataView {
  return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

import { type Camera, Group, Vector3 } from "three";
import { Line2 } from "three/addons/lines/Line2.js";
import { LineGeometry } from "three/addons/lines/LineGeometry.js";
import { LineMaterial } from "three/addons/lines/LineMaterial.js";
import type { Vec3 } from "../wire";
import { overlayMaterial } from "./lines";

const WIDTH = 4;
// Of the part that is behind something.
const HIDDEN_OPACITY = 0.45;
// A grenade leaves the eye close to the view, so whoever throws sees its arc end-on,
// as a point and a line straight down. Drawn from the other hand than the gun's, it
// can be seen for what it is. It joins the true path after this many ticks.
const HAND = new Vector3(-0.3, -0.25, 0);
// The line itself begins this much ahead, as Three.js breaks one up that goes back
// to the plane of the camera.
const START = new Vector3(-0.3, -0.25, -0.15);
const JOIN_TICKS = 20;
// From this far away, in metres, nothing of it is shifted any more.
const HAND_REACH = 2;

/** What of a path is on screen right now, as it was handed to the GPU. */
export interface DrawnArc {
  /** The first point of the path. The line begins before it, at the hand. */
  start: Vec3;
  end: Vec3;
  /** How many points of the path it goes through. */
  points: number;
}

/**
 * The path of a throw. It is never hidden: what is behind something is drawn
 * fainter.
 */
export class ThrowArc {
  readonly group = new Group();
  readonly #hidden: Line2;
  readonly #open: Line2;
  readonly #hand = new Vector3();
  readonly #start = new Vector3();
  readonly #eye = new Vector3();
  #geometry = new LineGeometry();
  #path: readonly Vec3[] | null = null;
  #wasShifted = false;

  constructor(color: number) {
    const hidden = overlayMaterial(color, WIDTH);
    hidden.opacity = HIDDEN_OPACITY;
    this.#hidden = new Line2(this.#geometry, hidden);
    this.#hidden.renderOrder = 1;
    this.#open = new Line2(
      this.#geometry,
      new LineMaterial({ color, linewidth: WIDTH }),
    );
    this.group.add(this.#hidden, this.#open);
    for (const line of [this.#hidden, this.#open]) {
      // The bounds do not follow the line.
      line.frustumCulled = false;
    }
    this.group.visible = false;
  }

  /** Draws `path` as `camera` sees it, or nothing if there is none. */
  update(camera: Camera, path: readonly Vec3[] | null): void {
    this.group.visible = path !== null && path.length > 1;
    if (!path || !this.group.visible) return;
    camera.getWorldPosition(this.#eye);
    const [{ x, y, z }] = path;
    const away = Math.hypot(this.#eye.x - x, this.#eye.y - y, this.#eye.z - z);
    const share = Math.max(0, 1 - away / HAND_REACH);
    const isShifted = share > 0;
    // The hand moves with the view.
    if (path === this.#path && !isShifted && !this.#wasShifted) return;
    this.#path = path;
    this.#wasShifted = isShifted;

    this.#hand.copy(HAND).applyQuaternion(camera.quaternion);
    this.#hand.multiplyScalar(share);
    this.#start.copy(START).applyQuaternion(camera.quaternion);
    this.#start.multiplyScalar(share);
    const join = Math.min(JOIN_TICKS, path.length - 1);
    // The path begins a tick after the throw. This is where it came from.
    const [first, second] = path;
    const origin = [
      2 * first.x - second.x + this.#start.x,
      2 * first.y - second.y + this.#start.y,
      2 * first.z - second.z + this.#start.z,
    ];
    const positions = path.flatMap((point, tick) => {
      const part = Math.max(0, 1 - tick / join);
      return [
        point.x + this.#hand.x * part,
        point.y + this.#hand.y * part,
        point.z + this.#hand.z * part,
      ];
    });
    this.#fit(path.length).setPositions([...origin, ...positions]);
  }

  /** What is on screen, or `null` if nothing is. */
  get drawn(): DrawnArc | null {
    if (!this.group.visible) return null;
    const { instanceStart, instanceEnd } = this.#open.geometry.attributes;
    const last = instanceEnd.count - 1;
    return {
      start: {
        x: instanceStart.getX(1),
        y: instanceStart.getY(1),
        z: instanceStart.getZ(1),
      },
      end: {
        x: instanceEnd.getX(last),
        y: instanceEnd.getY(last),
        z: instanceEnd.getZ(last),
      },
      points: instanceEnd.count,
    };
  }

  /** A geometry for this many segments. Three.js never draws more than at first. */
  #fit(segments: number): LineGeometry {
    if (this.#geometry.attributes.instanceStart?.count !== segments) {
      this.#geometry.dispose();
      this.#geometry = new LineGeometry();
      this.#hidden.geometry = this.#geometry;
      this.#open.geometry = this.#geometry;
    }
    return this.#geometry;
  }
}

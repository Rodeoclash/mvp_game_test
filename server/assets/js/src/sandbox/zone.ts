import {
  BufferAttribute,
  BufferGeometry,
  DoubleSide,
  Group,
  Mesh,
  MeshBasicMaterial,
  OctahedronGeometry,
  Quaternion,
  Vector3,
} from "three";
import { Line2 } from "three/addons/lines/Line2.js";
import { LineGeometry } from "three/addons/lines/LineGeometry.js";
import { LineMaterial } from "three/addons/lines/LineMaterial.js";
import type { ShownZone } from "./session";

const LIVE_COLOR = 0x35ff7a;
const DEAD_COLOR = 0xff3b30;
const OUTLINE_COLOR = 0x0b1016;
const SIDES = 64;
// The true tip is at the camera, from where the sides cannot be seen. Drawing
// it a little lower shows them, like the beam of a torch held at the chest.
const TIP_DROP = 0.35;
// Size of the anchor on screen: metres for each metre of distance.
const ANCHOR_SIZE = 0.005;

const FORWARD = new Vector3(0, 0, 1);

/** The firing cone: a ring around the anchor, and faint sides leading to it. */
export class ZoneCone {
  readonly group = new Group();
  readonly #ring = new Group();
  readonly #ringMaterial = ringMaterial(LIVE_COLOR, 3);
  readonly #surface = new MeshBasicMaterial({
    side: DoubleSide,
    transparent: true,
    depthWrite: false,
  });
  readonly #sides = new Mesh(sidesGeometry(), this.#surface);
  // Shines through walls, so that it still shows where a hidden zone is.
  readonly #anchorMaterial = new MeshBasicMaterial({
    transparent: true,
    depthTest: false,
  });
  readonly #anchor = new Mesh(new OctahedronGeometry(1), this.#anchorMaterial);

  readonly #center = new Vector3();
  readonly #tip = new Vector3();
  readonly #axis = new Vector3();
  readonly #right = new Vector3();
  readonly #up = new Vector3();
  readonly #rotation = new Quaternion();

  constructor() {
    const circle = new LineGeometry();
    circle.setPositions(
      Array.from({ length: SIDES + 1 }, (_, i) => {
        const angle = (2 * Math.PI * i) / SIDES;
        return [Math.cos(angle), Math.sin(angle), 0];
      }).flat(),
    );
    this.#ring.add(
      new Line2(circle, ringMaterial(OUTLINE_COLOR, 6)),
      new Line2(circle, this.#ringMaterial),
    );
    for (const [order, line] of this.#ring.children.entries()) {
      line.renderOrder = order + 1;
    }
    this.#anchor.renderOrder = 3;
    this.#sides.matrixAutoUpdate = false;
    this.#sides.frustumCulled = false;
    this.group.add(this.#sides, this.#ring, this.#anchor);
  }

  update(eye: Vector3, zone: ShownZone | null): void {
    this.group.visible = zone !== null;
    if (!zone) return;
    const { anchor, radius, live } = zone;
    const color = live ? LIVE_COLOR : DEAD_COLOR;
    this.#ringMaterial.color.setHex(color);
    this.#surface.color.setHex(color);
    this.#surface.opacity = live ? 0.1 : 0.05;
    this.#anchorMaterial.color.setHex(color);

    this.#center.set(anchor.x, anchor.y, anchor.z);
    this.#axis.subVectors(this.#center, eye);
    const distance = this.#axis.length();
    this.#rotation.setFromUnitVectors(FORWARD, this.#axis.normalize());
    this.#ring.position.copy(this.#center);
    this.#ring.quaternion.copy(this.#rotation);
    this.#ring.scale.setScalar(radius);
    this.#anchor.position.copy(this.#center);
    this.#anchor.scale.setScalar(ANCHOR_SIZE * distance);

    this.#tip.copy(eye);
    this.#tip.y -= TIP_DROP;
    this.#right.set(radius, 0, 0).applyQuaternion(this.#rotation);
    this.#up.set(0, radius, 0).applyQuaternion(this.#rotation);
    this.#axis.subVectors(this.#center, this.#tip);
    this.#sides.matrix
      .makeBasis(this.#right, this.#up, this.#axis)
      .setPosition(this.#tip);
  }
}

function ringMaterial(color: number, linewidth: number): LineMaterial {
  // Drawn over everything: seen from the eye, the ring is the edge of the cone
  // at every distance, also where the circle itself is under the floor.
  return new LineMaterial({
    color,
    linewidth,
    transparent: true,
    depthTest: false,
  });
}

/** The sides from a tip at the origin to a unit circle at z = 1. */
function sidesGeometry(): BufferGeometry {
  const points: number[] = [];
  for (let i = 0; i < SIDES; i++) {
    const from = (2 * Math.PI * i) / SIDES;
    const to = (2 * Math.PI * (i + 1)) / SIDES;
    points.push(0, 0, 0, Math.cos(from), Math.sin(from), 1);
    points.push(Math.cos(to), Math.sin(to), 1);
  }
  const geometry = new BufferGeometry();
  geometry.setAttribute(
    "position",
    new BufferAttribute(new Float32Array(points), 3),
  );
  return geometry;
}

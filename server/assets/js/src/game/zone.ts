import {
  BufferAttribute,
  BufferGeometry,
  DoubleSide,
  Group,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  OctahedronGeometry,
  Quaternion,
  Vector3,
} from "three";
import { Line2 } from "three/addons/lines/Line2.js";
import { circleGeometry, overlayMaterial } from "./lines";
import type { ShownZone } from "./session";

const LIVE_COLOR = 0x35ff7a;
const DEAD_COLOR = 0xff3b30;
const AIMING_COLOR = 0xffd23f;
const LOCKED_COLOR = 0xffffff;
const OUTLINE_COLOR = 0x0b1016;
const SIDES = 64;
const METER_SIDES = 120;
const METER_WIDTH = 5;
const LOCKED_WIDTH = 8;
// The meter goes around the ring, but never gets too small to read or larger than
// the screen. All in metres for each metre of distance.
const METER_GAP = 0.018;
const METER_MIN_RADIUS = 0.045;
const METER_MAX_RADIUS = 0.42;
// The true tip is at the camera, from where the sides cannot be seen. Drawing
// it a little lower shows them, like the beam of a torch held at the chest.
const TIP_DROP = 0.35;
// Size of the anchor on screen: metres for each metre of distance.
const ANCHOR_SIZE = 0.005;

const UP = new Vector3(0, 1, 0);

/**
 * The firing cone: a ring around the anchor, and faint sides leading to it. A meter
 * around the ring is about the aim. While planning, its length is the time that the
 * zone takes to aim. In the playback, it fills up until the user fires.
 */
export class ZoneCone {
  readonly group = new Group();
  readonly #ring = new Group();
  // Seen from the eye, the ring is the edge of the cone at every distance, also
  // where the circle itself is under the floor.
  readonly #ringMaterial = overlayMaterial(LIVE_COLOR, 3);
  readonly #surface = new MeshBasicMaterial({
    side: DoubleSide,
    transparent: true,
    depthWrite: false,
    // As it is drawn lower, a cover that the zone goes over would cut it off.
    depthTest: false,
  });
  readonly #sides = new Mesh(sidesGeometry(), this.#surface);
  // Shines through walls, so that it still shows where a hidden zone is.
  readonly #anchorMaterial = new MeshBasicMaterial({
    transparent: true,
    depthTest: false,
  });
  readonly #anchor = new Mesh(new OctahedronGeometry(1), this.#anchorMaterial);
  readonly #meter = new Group();
  readonly #meterArc = circleGeometry(METER_SIDES);
  readonly #meterMaterial = overlayMaterial(AIMING_COLOR, METER_WIDTH);
  #meterShare = 0;

  readonly #center = new Vector3();
  readonly #tip = new Vector3();
  readonly #axis = new Vector3();
  readonly #right = new Vector3();
  readonly #up = new Vector3();
  readonly #rotation = new Quaternion();
  readonly #facing = new Matrix4();

  constructor() {
    const circle = circleGeometry(SIDES);
    this.#ring.add(
      new Line2(circle, overlayMaterial(OUTLINE_COLOR, 6)),
      new Line2(circle, this.#ringMaterial),
    );
    this.#meter.add(
      new Line2(
        circleGeometry(METER_SIDES),
        overlayMaterial(OUTLINE_COLOR, METER_WIDTH + 4),
      ),
      new Line2(this.#meterArc, this.#meterMaterial),
    );
    for (const { children } of [this.#ring, this.#meter]) {
      for (const [order, line] of children.entries()) {
        line.renderOrder = order + 1;
      }
    }
    this.#anchor.renderOrder = 3;
    this.#sides.matrixAutoUpdate = false;
    this.#sides.frustumCulled = false;
    this.group.add(this.#sides, this.#ring, this.#meter, this.#anchor);
  }

  /** How much of the meter is full, from 0 to 1, or `null` if none is drawn. */
  get meter(): number | null {
    return this.group.visible && this.#meter.visible ? this.#meterShare : null;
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
    // Faces the eye, with the top up.
    this.#facing.lookAt(eye, this.#center, UP);
    this.#rotation.setFromRotationMatrix(this.#facing);
    this.#ring.position.copy(this.#center);
    this.#ring.quaternion.copy(this.#rotation);
    this.#ring.scale.setScalar(radius);
    this.#anchor.position.copy(this.#center);
    this.#anchor.scale.setScalar(ANCHOR_SIZE * distance);
    this.#updateMeter(zone, distance);

    this.#tip.copy(eye);
    this.#tip.y -= TIP_DROP;
    this.#right.set(radius, 0, 0).applyQuaternion(this.#rotation);
    this.#up.set(0, radius, 0).applyQuaternion(this.#rotation);
    this.#axis.subVectors(this.#center, this.#tip);
    this.#sides.matrix
      .makeBasis(this.#right, this.#up, this.#axis)
      .setPosition(this.#tip);
  }

  #updateMeter({ radius, aimed, aimTicks }: ShownZone, distance: number): void {
    const { least, worst } = aimTicks;
    // A zone that needs no time at all has no meter.
    const share = aimed ?? (worst && least / worst);
    this.#meterShare = share;
    this.#meter.visible = share > 0;
    this.#meterArc.instanceCount = Math.ceil(share * METER_SIDES);
    const isLocked = aimed === 1;
    this.#meterMaterial.color.setHex(isLocked ? LOCKED_COLOR : AIMING_COLOR);
    this.#meterMaterial.linewidth = isLocked ? LOCKED_WIDTH : METER_WIDTH;
    this.#meter.position.copy(this.#center);
    this.#meter.quaternion.copy(this.#rotation);
    const wanted = radius / distance + METER_GAP;
    this.#meter.scale.setScalar(
      distance * Math.max(METER_MIN_RADIUS, Math.min(METER_MAX_RADIUS, wanted)),
    );
  }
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

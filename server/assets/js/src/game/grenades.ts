import {
  CircleGeometry,
  DoubleSide,
  Group,
  IcosahedronGeometry,
  Mesh,
  MeshBasicMaterial,
  type Vector3,
} from "three";
import { Line2 } from "three/addons/lines/Line2.js";
import { LineGeometry } from "three/addons/lines/LineGeometry.js";
import { LineMaterial } from "three/addons/lines/LineMaterial.js";
import type { Vec3 } from "../wire";
import { Billboard } from "./billboard";
import { circleGeometry, overlayMaterial } from "./lines";
import type { PastEvent } from "./playback";
import { Pool, place } from "./pool";
import type { Session } from "./session";

const LIVE_COLOR = 0xff2d2d;
const ARMED_COLOR = 0xffa21f;
const FIREBALL_COLOR = 0xfff0b0;
const SIDES = 64;
const LIFT = 0.03;
const BALL_RADIUS = 0.1;
// Smallest size on screen: metres for each metre of distance.
const MIN_BALL_SIZE = 0.008;
const BLAST_TICKS = 24;
// Share of a blast's time in which it grows to its full size.
const BLAST_GROWTH = 0.35;
const FIREBALL_SIZE = 0.35;
const LABEL_WIDTH = 160;
const LABEL_HEIGHT = 72;
const LABEL_SCALE = 0.1;

export interface GrenadeOptions {
  /** How far a blast reaches, in metres. */
  grenadeRadius: number;
  tickRate: number;
}

/** Live grenades, the throw that is armed, and blasts. */
export class Grenades {
  readonly group = new Group();
  readonly #groundBelow: (point: Vec3) => number;
  readonly #live: Marker[] = [];
  readonly #armed = new Marker(ARMED_COLOR);
  readonly #arc = new Line2(
    new LineGeometry(),
    new LineMaterial({ color: ARMED_COLOR, linewidth: 4 }),
  );
  readonly #blasts = new Pool(
    this.group,
    new IcosahedronGeometry(1, 4),
    // Also seen from within.
    new MeshBasicMaterial({
      color: ARMED_COLOR,
      side: DoubleSide,
      transparent: true,
      opacity: 0.4,
      depthWrite: false,
    }),
  );
  readonly #fireballs = new Pool(
    this.group,
    new IcosahedronGeometry(1, 2),
    new MeshBasicMaterial({ color: FIREBALL_COLOR }),
  );
  #options: GrenadeOptions = { grenadeRadius: 0, tickRate: 1 };
  #drawnPath: readonly Vec3[] | null = null;

  /** `groundBelow` tells the height of the level under a point. */
  constructor(groundBelow: (point: Vec3) => number) {
    this.#groundBelow = groundBelow;
    // The bounds do not follow the line.
    this.#arc.frustumCulled = false;
    this.group.add(this.#arc, this.#armed.group);
  }

  load(options: GrenadeOptions): void {
    this.#options = options;
  }

  update(eye: Vector3, session: Session): void {
    const isPlanning = session.phase === "planning";
    const { grenadeRadius: radius, tickRate } = this.#options;
    const { grenades } = session;
    for (const [i, { pos, fuse }] of grenades.entries()) {
      this.#live[i] ??= this.#newMarker();
      const seconds = (fuse / tickRate).toFixed(1);
      this.#live[i].show(eye, pos, this.#groundBelow(pos), radius, seconds);
    }
    for (const marker of this.#live.slice(grenades.length)) {
      marker.group.visible = false;
    }
    this.#updateThrow(eye, isPlanning ? session.slice.grenade?.path : null);
    this.#updateBlasts(isPlanning ? [] : session.events);
  }

  #newMarker(): Marker {
    const marker = new Marker(LIVE_COLOR);
    this.group.add(marker.group);
    return marker;
  }

  #updateThrow(eye: Vector3, path: readonly Vec3[] | null | undefined): void {
    const end = path?.at(-1);
    this.#arc.visible = end !== undefined;
    this.#armed.group.visible = end !== undefined;
    if (!path || !end) return;
    const { grenadeRadius } = this.#options;
    this.#armed.show(eye, end, this.#groundBelow(end), grenadeRadius);
    if (path === this.#drawnPath) return;
    this.#drawnPath = path;
    this.#arc.geometry.dispose();
    this.#arc.geometry = new LineGeometry().setPositions(
      path.flatMap(({ x, y, z }) => [x, y, z]),
    );
  }

  #updateBlasts(events: readonly PastEvent[]): void {
    const { grenadeRadius } = this.#options;
    this.#blasts.begin();
    this.#fireballs.begin();
    for (const { event, age } of events) {
      if (event.kind !== "blast" || age >= BLAST_TICKS) continue;
      const share = age / BLAST_TICKS;
      const blast = place(this.#blasts.next(), event.point);
      // Never quite zero, which has no inverse.
      const size = Math.min(1, Math.max(0.1, share / BLAST_GROWTH));
      blast.scale.setScalar(grenadeRadius * size);
      const fireball = place(this.#fireballs.next(), event.point);
      const left = FIREBALL_SIZE * (1 - share);
      fireball.scale.setScalar(grenadeRadius * left);
    }
    this.#blasts.end();
    this.#fireballs.end();
  }
}

/** A grenade, with the reach of its blast on the ground below. */
class Marker {
  readonly group = new Group();
  readonly #reach = new Group();
  readonly #ball: Mesh;
  readonly #countdown = new Countdown();

  constructor(color: number) {
    // The outline shines through walls, as the blast may be behind one.
    const outline = new Line2(circleGeometry(SIDES), overlayMaterial(color, 3));
    const disc = new Mesh(
      new CircleGeometry(1, SIDES),
      new MeshBasicMaterial({
        color,
        side: DoubleSide,
        transparent: true,
        opacity: 0.25,
        depthWrite: false,
      }),
    );
    this.#reach.add(disc, outline);
    this.#reach.rotation.x = -Math.PI / 2;
    this.#ball = new Mesh(
      new IcosahedronGeometry(1, 2),
      new MeshBasicMaterial({ color }),
    );
    this.group.add(this.#reach, this.#ball, this.#countdown.sprite);
  }

  /** `seconds` are those left until the blast, if they are running. */
  show(
    eye: Vector3,
    pos: Vec3,
    ground: number,
    radius: number,
    seconds?: string,
  ): void {
    this.group.visible = true;
    this.#reach.position.set(pos.x, ground + LIFT, pos.z);
    this.#reach.scale.setScalar(radius);
    place(this.#ball, pos);
    const distance = this.#ball.position.distanceTo(eye);
    const size = Math.max(BALL_RADIUS, MIN_BALL_SIZE * distance);
    this.#ball.scale.setScalar(size);
    const { sprite } = this.#countdown;
    sprite.visible = seconds !== undefined;
    sprite.position.set(pos.x, pos.y + 2 * size, pos.z);
    if (seconds !== undefined) this.#countdown.update(`${seconds} s`);
  }
}

/** The time until a blast, legible from anywhere. */
class Countdown {
  readonly #billboard = new Billboard(LABEL_WIDTH, LABEL_HEIGHT, LABEL_SCALE, {
    depthTest: false,
  });
  #drawnText = "";

  constructor() {
    this.sprite.renderOrder = 4;
  }

  get sprite() {
    return this.#billboard.sprite;
  }

  update(text: string): void {
    if (text === this.#drawnText) return;
    this.#drawnText = text;
    this.#billboard.draw((context) => {
      context.fillStyle = "#b30d0d";
      context.fillRect(0, 0, LABEL_WIDTH, LABEL_HEIGHT);
      context.fillStyle = "#ffffff";
      context.font = "bold 48px sans-serif";
      context.textAlign = "center";
      context.textBaseline = "middle";
      context.fillText(text, LABEL_WIDTH / 2, LABEL_HEIGHT / 2);
    });
  }
}

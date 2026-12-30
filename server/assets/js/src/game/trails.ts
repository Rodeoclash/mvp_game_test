import {
  CapsuleGeometry,
  ConeGeometry,
  Group,
  type Material,
  Mesh,
  MeshBasicMaterial,
  Vector3,
} from "three";
import { Line2 } from "three/addons/lines/Line2.js";
import { LineGeometry } from "three/addons/lines/LineGeometry.js";
import type { LineMaterial } from "three/addons/lines/LineMaterial.js";
import { LineSegments2 } from "three/addons/lines/LineSegments2.js";
import { LineSegmentsGeometry } from "three/addons/lines/LineSegmentsGeometry.js";
import type { Trail } from "../sim";
import { overlayMaterial } from "./lines";
import { tintOf } from "./tint";

const WIDTH = 2;
const LINE_OPACITY = 0.6;
const GHOST_OPACITY = 0.2;
// Height over the ground, in metres.
const LIFT = 0.06;
// From one arrowhead to the next, so that their spacing shows the speed.
const MARK_TICKS = 10;
const MARK_RADIUS = 0.1;
const MARK_LENGTH = 0.35;
// Of the cross where somebody died: half its size in metres, and its width in pixels.
const CROSS_REACH = 0.3;
const CROSS_WIDTH = 5;

const FORWARD = new Vector3(0, 0, 1);

export interface TrailOptions {
  playerRadius: number;
  playerHeight: number;
}

interface Style {
  line: LineMaterial;
  cross: LineMaterial;
  mark: Material;
  ghost: Material;
}

/**
 * Where the user saw the others go in the last slice: a thin line for each stretch,
 * with an arrowhead for every few ticks of the slice, a faint body where somebody was
 * seen to start, and a cross where somebody was seen to die. Drawn over everything, as
 * walls can hide by now what was in sight then.
 */
export class Trails {
  readonly group = new Group();
  readonly #mark = new ConeGeometry(MARK_RADIUS, MARK_LENGTH, 12).rotateX(
    Math.PI / 2,
  );
  readonly #cross = crossGeometry();
  // By player index.
  readonly #styles = new Map<number, Style>();
  readonly #direction = new Vector3();
  #ghost = new CapsuleGeometry();
  #lines: LineGeometry[] = [];
  #built: readonly Trail[] = [];

  constructor() {
    this.group.visible = false;
  }

  /** For players of another size. */
  load({ playerRadius: radius, playerHeight: height }: TrailOptions): void {
    this.#clear();
    this.#ghost.dispose();
    this.#ghost = new CapsuleGeometry(radius, height - 2 * radius, 8, 24);
    this.#ghost.translate(0, height / 2, 0);
  }

  update(trails: readonly Trail[]): void {
    this.group.visible = trails.length > 0;
    if (!this.group.visible || trails === this.#built) return;
    this.#clear();
    this.#built = trails;
    for (const trail of trails) this.#build(trail);
  }

  /** The trails on screen right now. */
  get drawn(): readonly Trail[] {
    return this.group.visible ? this.#built : [];
  }

  #build({ player, firstTick, path, died }: Trail): void {
    const style = this.#styleOf(player);
    if (firstTick === 0) {
      const ghost = new Mesh(this.#ghost, style.ghost);
      ghost.position.set(path[0].x, path[0].y, path[0].z);
      this.group.add(ghost);
    }
    // Somebody seen for a single tick leaves no line.
    if (path.length > 1) {
      const line = new LineGeometry().setPositions(
        path.flatMap(({ x, y, z }) => [x, y + LIFT, z]),
      );
      this.#lines.push(line);
      this.group.add(new Line2(line, style.line));
    }
    if (died) {
      const cross = new LineSegments2(this.#cross, style.cross);
      const { x, y, z } = path[path.length - 1];
      cross.position.set(x, y + CROSS_REACH, z);
      this.group.add(cross);
    }
    // Also at the end of the slice, as walls can hide the body that stands there.
    const firstMark = MARK_TICKS - 1 - (firstTick % MARK_TICKS);
    // The first place of a stretch has no direction.
    for (let i = firstMark || MARK_TICKS; i < path.length; i += MARK_TICKS) {
      const { x, y, z } = path[i];
      const before = path[i - 1];
      this.#direction.set(x - before.x, y - before.y, z - before.z);
      // Nowhere to point to for someone who stands.
      if (this.#direction.lengthSq() < 1e-6) continue;
      const mark = new Mesh(this.#mark, style.mark);
      mark.position.set(x, y + LIFT, z);
      mark.quaternion.setFromUnitVectors(FORWARD, this.#direction.normalize());
      this.group.add(mark);
    }
    // Under the zone, which is drawn over everything as well.
    for (const part of this.group.children) part.renderOrder = -1;
  }

  #clear(): void {
    this.group.clear();
    for (const line of this.#lines) line.dispose();
    this.#lines = [];
    this.#built = [];
  }

  #styleOf(player: number): Style {
    let style = this.#styles.get(player);
    if (!style) {
      const color = tintOf(player);
      const line = overlayMaterial(color, WIDTH);
      line.opacity = LINE_OPACITY;
      const solid = (opacity: number) =>
        new MeshBasicMaterial({
          color,
          opacity,
          transparent: true,
          depthTest: false,
        });
      style = {
        line,
        cross: overlayMaterial(color, CROSS_WIDTH),
        mark: solid(LINE_OPACITY),
        ghost: solid(GHOST_OPACITY),
      };
      this.#styles.set(player, style);
    }
    return style;
  }
}

/** The diagonals of a cube, which are a cross from every side. */
function crossGeometry(): LineSegmentsGeometry {
  const diagonals = [
    [1, 1],
    [1, -1],
    [-1, 1],
    [-1, -1],
  ].flatMap(([x, z]) => [x, 1, z, -x, -1, -z]);
  return new LineSegmentsGeometry().setPositions(
    diagonals.map((value) => value * CROSS_REACH),
  );
}

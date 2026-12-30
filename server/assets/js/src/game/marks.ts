import {
  BufferAttribute,
  BufferGeometry,
  DoubleSide,
  Group,
  Mesh,
  MeshBasicMaterial,
  type Vector3,
} from "three";
import { Billboard } from "./billboard";
import type { Zone, ZoneName } from "./level";

/** What a place is called, and its colour. */
const LOOKS: Record<ZoneName, { text: string; color: string }> = {
  objective: { text: "Objective", color: "#ffd23f" },
  extract_0: { text: "Extraction 1", color: "#1f9bff" },
  extract_1: { text: "Extraction 2", color: "#ff7a1a" },
};
// Metres between the mark and the level, which can have faces where it ends.
const GAP = 0.05;
const BORDER_WIDTH = 0.2;
const CURTAIN_HEIGHT = 1.2;
const BORDER_ALPHA = 0.9;
const FLOOR_ALPHA = 0.14;
const CURTAIN_ALPHA = 0.4;
const LABEL_LIFT = 2.6;
const LABEL_WIDTH = 256;
const LABEL_HEIGHT = 48;
// Share of half the screen's width, at any distance.
const LABEL_SCALE = 0.13;

/** The places of a level that matter to both sides. */
export class Marks {
  readonly group = new Group();
  #marks: { zone: Zone; body: Mesh; label: Billboard }[] = [];
  #scale = 1;

  /** The names of what is shown. */
  get names(): ZoneName[] {
    return this.#marks.map(({ zone }) => zone.name);
  }

  load(zones: readonly Zone[], scale: number): void {
    for (const { body, label } of this.#marks) {
      body.geometry.dispose();
      (body.material as MeshBasicMaterial).dispose();
      label.dispose();
    }
    this.group.clear();
    this.#scale = scale;
    this.#marks = zones.map((zone) => {
      const body = buildMark(zone, scale);
      const label = labelOf(zone, scale);
      this.group.add(body, label.sprite);
      return { zone, body, label };
    });
  }

  /** Hides the label of the place that `eye` is in. */
  update(eye: Vector3): void {
    for (const { zone, label } of this.#marks) {
      label.sprite.visible = !eye
        .toArray()
        .every(
          (value, axis) =>
            value >= zone.min[axis] * this.#scale &&
            value <= zone.max[axis] * this.#scale,
        );
    }
  }
}

/** A tinted floor with a border, and a curtain around it that fades upwards. */
export function buildMark({ name, min, max }: Zone, scale: number): Mesh {
  const [x0, z0] = [min[0], min[2]].map((value) => value * scale + GAP);
  const [x1, z1] = [max[0], max[2]].map((value) => value * scale - GAP);
  const floor = min[1] * scale + GAP;
  const top = Math.min(floor + CURTAIN_HEIGHT, max[1] * scale);
  const positions: number[] = [];
  const colors: number[] = [];
  const indices: number[] = [];
  /** Adds the four corners of a face in order, each with its opacity. */
  const addFace = (corners: [number, number, number, number][]) => {
    const first = positions.length / 3;
    for (const [x, y, z, alpha] of corners) {
      positions.push(x, y, z);
      colors.push(1, 1, 1, alpha);
    }
    indices.push(first, first + 1, first + 2, first, first + 2, first + 3);
  };
  const addFlat = (
    [ax, az, bx, bz]: [number, number, number, number],
    alpha: number,
  ) =>
    addFace([
      [ax, floor, az, alpha],
      [ax, floor, bz, alpha],
      [bx, floor, bz, alpha],
      [bx, floor, az, alpha],
    ]);
  const [innerX0, innerX1] = [x0 + BORDER_WIDTH, x1 - BORDER_WIDTH];
  const [innerZ0, innerZ1] = [z0 + BORDER_WIDTH, z1 - BORDER_WIDTH];
  addFlat([innerX0, innerZ0, innerX1, innerZ1], FLOOR_ALPHA);
  addFlat([x0, z0, x1, innerZ0], BORDER_ALPHA);
  addFlat([x0, innerZ1, x1, z1], BORDER_ALPHA);
  addFlat([x0, innerZ0, innerX0, innerZ1], BORDER_ALPHA);
  addFlat([innerX1, innerZ0, x1, innerZ1], BORDER_ALPHA);
  const corners = [
    [x0, z0],
    [x1, z0],
    [x1, z1],
    [x0, z1],
  ];
  for (const [i, [ax, az]] of corners.entries()) {
    const [bx, bz] = corners[(i + 1) % corners.length];
    addFace([
      [ax, floor, az, CURTAIN_ALPHA],
      [bx, floor, bz, CURTAIN_ALPHA],
      [bx, top, bz, 0],
      [ax, top, az, 0],
    ]);
  }
  const geometry = new BufferGeometry();
  geometry.setAttribute(
    "position",
    new BufferAttribute(new Float32Array(positions), 3),
  );
  // With a fourth number, three.js takes it for the opacity.
  geometry.setAttribute(
    "color",
    new BufferAttribute(new Float32Array(colors), 4),
  );
  geometry.setIndex(indices);
  const mark = new Mesh(
    geometry,
    new MeshBasicMaterial({
      color: LOOKS[name].color,
      vertexColors: true,
      transparent: true,
      depthWrite: false,
      side: DoubleSide,
    }),
  );
  // Before everything else that is translucent, like trails and explosions.
  mark.renderOrder = -1;
  return mark;
}

/** The name of a place, which shows through walls to say where it is. */
function labelOf({ name, min, max }: Zone, scale: number): Billboard {
  const { text, color } = LOOKS[name];
  const label = new Billboard(LABEL_WIDTH, LABEL_HEIGHT, LABEL_SCALE, {
    depthTest: false,
    transparent: true,
    opacity: 0.9,
  });
  label.sprite.position.set(
    ((min[0] + max[0]) / 2) * scale,
    Math.min(max[1] * scale, min[1] * scale + LABEL_LIFT),
    ((min[2] + max[2]) / 2) * scale,
  );
  label.sprite.renderOrder = -1;
  label.draw((context) => {
    context.fillStyle = "#10151c";
    context.fillRect(0, 0, LABEL_WIDTH, LABEL_HEIGHT);
    context.fillStyle = color;
    context.fillRect(0, LABEL_HEIGHT - 6, LABEL_WIDTH, 6);
    context.font = "bold 30px sans-serif";
    context.textAlign = "center";
    context.textBaseline = "middle";
    context.fillText(text, LABEL_WIDTH / 2, 22, LABEL_WIDTH - 16);
  });
  return label;
}

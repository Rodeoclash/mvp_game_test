import {
  BoxGeometry,
  BufferAttribute,
  type BufferGeometry,
  EdgesGeometry,
  Group,
  LineBasicMaterial,
  LineSegments,
  Mesh,
  MeshLambertMaterial,
  type Texture,
  Vector3,
} from "three";
import { ConvexGeometry } from "three/addons/geometries/ConvexGeometry.js";

type Vec3 = [number, number, number];

interface Ramp {
  min: Vec3;
  max: Vec3;
  rise: "+x" | "-x" | "+z" | "-z";
}

/** The parts of a map file that are drawn. See sim/src/map.rs. */
export interface LevelMap {
  boxes: { center: Vec3; half: Vec3 }[];
  ramps: Ramp[];
}

// The first box is the floor, so it gets the neutral tint.
const BOX_TINTS = [
  0x8d99a6, 0x7c8fb0, 0xb07c7c, 0x7cb08a, 0xb0a27c, 0x9a7cb0, 0x7cacb0,
];
const RAMP_TINT = 0xd9a441;
const EDGE_COLOR = 0x10151c;

/** Builds the level with every coordinate multiplied by `scale`. */
export function buildLevel(map: LevelMap, scale: number, grid: Texture): Group {
  const level = new Group();
  map.boxes.forEach((box, index) => {
    addSolid(level, boxGeometry(box), BOX_TINTS[index % BOX_TINTS.length]);
  });
  for (const ramp of map.ramps) {
    addSolid(level, new ConvexGeometry(rampPoints(ramp)), RAMP_TINT);
  }
  return level;

  function addSolid(group: Group, shape: BufferGeometry, tint: number): void {
    shape.scale(scale, scale, scale);
    setMetreUvs(shape);
    const solid = new MeshLambertMaterial({ color: tint, map: grid });
    // Pushes the faces back so that the edge lines are drawn over them.
    solid.polygonOffset = true;
    solid.polygonOffsetFactor = 1;
    solid.polygonOffsetUnits = 1;
    const edge = new LineBasicMaterial({ color: EDGE_COLOR });
    group.add(
      new Mesh(shape, solid),
      new LineSegments(new EdgesGeometry(shape), edge),
    );
  }
}

/** Frees the GPU memory of a level. */
export function disposeLevel(level: Group): void {
  for (const child of level.children) {
    const { geometry, material } = child as Mesh<
      BufferGeometry,
      MeshLambertMaterial
    >;
    geometry.dispose();
    material.dispose();
  }
}

function boxGeometry({ center, half }: LevelMap["boxes"][number]) {
  const [x, y, z] = half;
  return new BoxGeometry(2 * x, 2 * y, 2 * z).translate(...center);
}

/** The four bottom corners, then the two top corners on the high edge. */
function rampPoints({ min, max, rise }: Ramp): Vector3[] {
  const [x0, y0, z0] = min;
  const [x1, y1, z1] = max;
  const top = {
    "+x": [
      [x1, z0],
      [x1, z1],
    ],
    "-x": [
      [x0, z0],
      [x0, z1],
    ],
    "+z": [
      [x0, z1],
      [x1, z1],
    ],
    "-z": [
      [x0, z0],
      [x1, z0],
    ],
  }[rise];
  return [
    new Vector3(x0, y0, z0),
    new Vector3(x1, y0, z0),
    new Vector3(x0, y0, z1),
    new Vector3(x1, y0, z1),
    ...top.map(([x, z]) => new Vector3(x, y1, z)),
  ];
}

/** Maps the texture onto each face so that it repeats once per metre. */
function setMetreUvs(geometry: BufferGeometry): void {
  const { position, normal } = geometry.attributes;
  const uvs = new Float32Array(2 * position.count);
  for (let i = 0; i < position.count; i++) {
    const nx = Math.abs(normal.getX(i));
    const ny = Math.abs(normal.getY(i));
    const nz = Math.abs(normal.getZ(i));
    const facesX = nx > ny && nx > nz;
    const facesY = !facesX && ny >= nz;
    uvs[2 * i] = facesX ? position.getZ(i) : position.getX(i);
    uvs[2 * i + 1] = facesY ? position.getZ(i) : position.getY(i);
  }
  geometry.setAttribute("uv", new BufferAttribute(uvs, 2));
}

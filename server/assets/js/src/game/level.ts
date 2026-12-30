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
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";

type Vec3 = [number, number, number];

/** What a part is made of. */
export type Kind =
  | "asphalt"
  | "paving"
  | "grass"
  | "floor"
  | "wall"
  | "partition"
  | "fence"
  | "car"
  | "glass"
  | "furniture"
  | "foliage"
  | "metal"
  | "stairs"
  | "paint";

interface Box {
  center: Vec3;
  half: Vec3;
  kind?: Kind;
}

interface Ramp {
  min: Vec3;
  max: Vec3;
  rise: "+x" | "-x" | "+z" | "-z";
  kind?: Kind;
}

export type ZoneName = "objective" | "extract_0" | "extract_1";

/** A place that matters to the sides. */
export interface Zone {
  name: ZoneName;
  min: Vec3;
  max: Vec3;
}

/** The parts of a map file that are drawn. See sim/src/map.rs. */
export interface LevelMap {
  boxes: Box[];
  ramps: Ramp[];
  zones?: Zone[];
}

/** What faces are covered with. All repeat once per metre. */
export interface LevelTextures {
  /** Lines along the edges of each square metre. */
  grid: Texture;
  /** Like something coarse: grass, or asphalt. */
  grain: Texture;
}

interface Look {
  tint: number;
  texture: keyof LevelTextures | null;
}

const gridLook = (tint: number): Look => ({ tint, texture: "grid" });
const grainLook = (tint: number): Look => ({ tint, texture: "grain" });
const plainLook = (tint: number): Look => ({ tint, texture: null });

// The first box is the floor, so it gets the neutral tint.
const BOX_LOOKS = [
  0x8d99a6, 0x7c8fb0, 0xb07c7c, 0x7cb08a, 0xb0a27c, 0x9a7cb0, 0x7cacb0,
].map(gridLook);
const RAMP_LOOKS = [gridLook(0xd9a441)];
// The parts of a kind take turns with its looks.
const KIND_LOOKS: Record<Kind, Look[]> = {
  asphalt: [grainLook(0x5c6168)],
  paving: [gridLook(0xc9c3b6)],
  grass: [grainLook(0x6fa653)],
  floor: [gridLook(0x9fb0bf)],
  wall: [gridLook(0xe6e1d6)],
  partition: [gridLook(0x8fc0b4)],
  fence: [gridLook(0xa8795a)],
  car: [0xb8323a, 0xd8dbe0, 0x2f5f9e, 0x3d444d, 0xc7a13a].map(plainLook),
  glass: [plainLook(0x26323d)],
  furniture: [plainLook(0xb58656)],
  foliage: [grainLook(0x3f7a3c)],
  metal: [plainLook(0x6b7682)],
  stairs: RAMP_LOOKS,
  paint: [plainLook(0xf2f2ea)],
};
const EDGE_COLOR = 0x10151c;

/** Reads a map file. */
export function parseLevel(map: Uint8Array): LevelMap {
  return JSON.parse(new TextDecoder().decode(map));
}

/**
 * Builds the level with every coordinate multiplied by `scale`. Everything of
 * one look is one mesh, as a level can have hundreds of parts.
 */
export function buildLevel(
  map: LevelMap,
  scale: number,
  textures: LevelTextures,
): Group {
  const level = new Group();
  const shapes = new Map<Look, BufferGeometry[]>();
  const edges: BufferGeometry[] = [];
  const counts = new Map<Kind | undefined, number>();
  const add = (
    kind: Kind | undefined,
    otherwise: Look[],
    shape: BufferGeometry,
  ) => {
    const count = counts.get(kind) ?? 0;
    counts.set(kind, count + 1);
    const looks = kind ? KIND_LOOKS[kind] : otherwise;
    const look = looks[count % looks.length];
    shape.scale(scale, scale, scale);
    const alike = shapes.get(look);
    if (alike) alike.push(shape);
    else shapes.set(look, [shape]);
    // Edges are where the faces of one part meet, so each part has its own.
    // Lines on the ground would be all edge.
    if (kind !== "paint") edges.push(new EdgesGeometry(shape));
  };
  for (const box of map.boxes) add(box.kind, BOX_LOOKS, boxGeometry(box));
  for (const ramp of map.ramps) {
    add(ramp.kind, RAMP_LOOKS, new ConvexGeometry(rampPoints(ramp)));
  }
  for (const [{ tint, texture }, alike] of shapes) {
    const solids = mergeGeometries(alike);
    setMetreUvs(solids);
    // Pushes the faces back so that the edge lines are drawn over them.
    const material = new MeshLambertMaterial({
      color: tint,
      map: texture && textures[texture],
      polygonOffset: true,
      polygonOffsetFactor: 1,
      polygonOffsetUnits: 1,
    });
    level.add(new Mesh(solids, material));
  }
  level.add(
    new LineSegments(
      mergeGeometries(edges),
      new LineBasicMaterial({ color: EDGE_COLOR }),
    ),
  );
  return level;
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

function boxGeometry({ center, half }: Box) {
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

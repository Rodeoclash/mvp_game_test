import {
  Box3,
  type BufferGeometry,
  LineSegments,
  Mesh,
  Raycaster,
  Texture,
  Vector3,
} from "three";
import { expect, test } from "vitest";
import {
  buildLevel,
  type Kind as LevelKind,
  parseLevel,
} from "../../src/game/level";
import { readPriv } from "../priv";

const textures = { grid: new Texture(), grain: new Texture() };

function levelOf(name: string, scale = 1) {
  const map = parseLevel(readPriv(`static/maps/${name}.json`));
  const level = buildLevel(map, scale, textures);
  level.updateMatrixWorld();
  return { map, level };
}

test.each(["arena01", "office01", "campus01", "office02"])(
  "%s is drawn whole, in a few meshes",
  (name) => {
    const { map, level } = levelOf(name);
    const count = (Kind: typeof Mesh | typeof LineSegments) =>
      level.children
        .filter((child) => child instanceof Kind)
        .map((child) => (child as Mesh<BufferGeometry>).geometry)
        .reduce(
          (sum, { index, attributes }) =>
            sum + (index?.count ?? attributes.position.count),
          0,
        );
    // 12 triangles and 12 edges for a box, 8 and 9 for a ramp.
    const boxes = map.boxes.length;
    const ramps = map.ramps.length;
    expect(count(Mesh)).toBe(3 * (12 * boxes + 8 * ramps));
    // Lines on the ground have no edges drawn.
    const lines = map.boxes.filter(({ kind }) => kind === "paint").length;
    expect(count(LineSegments)).toBe(2 * (12 * (boxes - lines) + 9 * ramps));
    expect(level.children.length).toBeLessThanOrEqual(20);
  },
);

test("what a part is made of decides how it looks", () => {
  const tintsOf = (...kinds: LevelKind[]) =>
    buildLevel(
      {
        boxes: kinds.map((kind, i) => ({
          center: [3 * i, 0, 0],
          half: [1, 1, 1],
          kind,
        })),
        ramps: [],
      },
      1,
      textures,
    )
      .children.filter((child) => child instanceof Mesh)
      .map(({ material }) => material.color.getHex());
  // Parts of other kinds in between change nothing.
  const [grass, asphalt] = tintsOf("grass", "asphalt", "grass");
  expect(tintsOf("asphalt", "grass")).toEqual([asphalt, grass]);
  expect(asphalt).not.toBe(grass);
  // Cars next to each other differ.
  expect(new Set(tintsOf("car", "glass", "car", "glass")).size).toBe(3);
});

test("the campus has its size, floors and ramps, at any scale", () => {
  const { level } = levelOf("campus01", 2);
  const { min, max } = new Box3().setFromObject(level);
  expect(min.toArray()).toEqual([-72, -2, -62]);
  expect(max.toArray()).toEqual([72, 16, 62]);

  const solids = level.children.filter((child) => child instanceof Mesh);
  const groundBelow = (x: number, y: number, z: number) => {
    const down = new Vector3(0, -1, 0);
    const ray = new Raycaster(new Vector3(x, y, z).multiplyScalar(2), down);
    return (ray.intersectObjects(solids)[0]?.point.y ?? Number.NaN) / 2;
  };
  // On the gallery, under it, and half-way up a ramp in the lobby.
  expect(groundBelow(-6.5, 4, 2)).toBeCloseTo(3.5);
  expect(groundBelow(-6.5, 3, 2)).toBeCloseTo(0);
  expect(groundBelow(3.75, 5, -4)).toBeCloseTo(1.75);
});

import { type Material, PerspectiveCamera, type Vector3 } from "three";
import { beforeEach, expect, test } from "vitest";
import { ThrowArc } from "../../src/game/arc";
import { instantiateSim, type Sim } from "../../src/sim";
import { decodeState, encodePlan, IDLE_FRAME, type Vec3 } from "../../src/wire";
import { readPriv } from "../priv";

// Where the eye is at spawn 0 of the arena.
const EYE: Vec3 = { x: -16, y: 1.6, z: 16 };

let sim: Sim;
let start: Uint8Array;
let arc: ThrowArc;
let camera: PerspectiveCamera;

beforeEach(async () => {
  sim = await instantiateSim(readPriv("static/sim/sim.wasm"));
  sim.init(
    readPriv("sim_fixtures/config.json"),
    readPriv("static/maps/arena01.json"),
  );
  start = sim.initialState(1, 0n);
  arc = new ThrowArc(0xffa21f);
  camera = cameraAt(EYE, 0);
});

/** Looks north, `pitch` centidegrees up, from `position`. */
function cameraAt({ x, y, z }: Vec3, pitch: number): PerspectiveCamera {
  const camera = new PerspectiveCamera(60, 16 / 9, 0.05, 1000);
  camera.position.set(x, y, z);
  camera.rotation.x = (pitch * Math.PI) / 18_000;
  camera.updateMatrixWorld();
  return camera;
}

function pathOf(pitch: number): Vec3[] {
  const turns = Array(pitch / 500).fill({ ...IDLE_FRAME, pitch: 500 });
  const plan = encodePlan([...turns, { ...IDLE_FRAME, throws: true }]);
  return sim.grenadePath(start, 0, plan);
}

function drawn() {
  if (!arc.drawn) throw new Error("nothing is drawn");
  return arc.drawn;
}

test("draws every point of the path, up to its end", () => {
  expect(arc.drawn).toBeNull();
  const path = pathOf(2000);
  arc.update(camera, path);
  expect(drawn()).toMatchObject({ end: path.at(-1), points: 90 });
  arc.update(camera, null);
  expect(arc.drawn).toBeNull();
});

test("the drawn end moves with the pitch", () => {
  const ends = [0, 1000, 2000].map((pitch) => {
    const path = pathOf(pitch);
    arc.update(cameraAt(EYE, pitch), path);
    expect(drawn().end).toEqual(path.at(-1));
    return drawn().end;
  });
  for (const [i, end] of ends.entries()) {
    for (const other of ends.slice(0, i)) {
      expect(Math.hypot(end.x - other.x, end.z - other.z)).toBeGreaterThan(0.5);
    }
  }
});

test("a path of another length is drawn whole as well", () => {
  const path = pathOf(2000);
  arc.update(camera, path.slice(0, 10));
  expect(drawn().points).toBe(10);
  arc.update(camera, path);
  expect(drawn()).toMatchObject({ end: path.at(-1), points: 90 });
});

test("whoever throws sees more than a line straight down", () => {
  const path = pathOf(0);
  arc.update(camera, path);
  const { start: first } = drawn();
  // On screen, where the true path starts in the very middle.
  const at = (point: Vec3): Vector3 =>
    camera.position.clone().set(point.x, point.y, point.z).project(camera);
  expect(Math.abs(at(path[0]).x)).toBeLessThan(0.01);
  expect(at(first).x).toBeLessThan(-0.3);

  // From elsewhere, it is where the grenade really flies.
  arc.update(cameraAt({ ...EYE, x: -10 }, 0), path);
  expect(drawn().start).toEqual(path[0]);
});

test("nothing in the way hides the arc", () => {
  const materials = arc.group.children.map(
    (line) => (line as unknown as { material: Material }).material,
  );
  expect(materials.some(({ depthTest }) => !depthTest)).toBe(true);
  for (const line of arc.group.children) {
    expect(line.frustumCulled).toBe(false);
  }
});

test("a throw as far as they go is drawn to its end", async () => {
  const constants = JSON.parse(
    new TextDecoder().decode(readPriv("sim_fixtures/config.json")),
  );
  const far = { ...constants, grenade_speed: 25, grenade_fuse_ticks: 120 };
  sim.init(
    new TextEncoder().encode(JSON.stringify(far)),
    readPriv("static/maps/campus01.json"),
  );
  start = sim.initialState(1, 0n);
  const [{ pose }] = decodeState(start).players;
  const path = pathOf(4500);
  arc.update(cameraAt({ ...pose, y: pose.y + 1.6 }, 4500), path);
  const { end, points } = drawn();
  expect(points).toBe(120);
  expect(end).toEqual(path.at(-1));
  expect(Math.hypot(end.x - pose.x, end.z - pose.z)).toBeGreaterThan(28);
});

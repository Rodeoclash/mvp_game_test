import { BoxGeometry, Mesh, Vector3 } from "three";
import { expect, test } from "vitest";
import { Sight } from "../../src/game/sight";

const SIZE = { playerRadius: 0.4, playerHeight: 1.8 };
const EYE = new Vector3(0, 1.6, 0);
const FEET = new Vector3(0, 0, -10);

/** A wall 5 m ahead of the eye, halfway to the body. */
function wall(width: number, height: number, x = 0): Mesh {
  const mesh = new Mesh(new BoxGeometry(width, height, 0.2));
  mesh.position.set(x, height / 2, -5);
  mesh.updateMatrixWorld();
  return mesh;
}

const sees = (...solids: Mesh[]) => new Sight().sees(EYE, FEET, SIZE, solids);

test("a body in the open is seen, and so is one with a wall behind it", () => {
  expect(sees()).toBe(true);
  const behind = wall(4, 3);
  behind.position.z = -12;
  behind.updateMatrixWorld();
  expect(sees(behind)).toBe(true);
});

test("a body behind a cover as high as itself is not seen", () => {
  // The name over it would stand out over this one.
  expect(sees(wall(4, 1.75))).toBe(false);
  expect(sees(wall(4, 5))).toBe(false);
});

test("a body is seen by its head over a cover, and by one side", () => {
  expect(sees(wall(4, 1.4))).toBe(true);
  // Hides everything to the right of the middle, and a little to the left.
  expect(sees(wall(2, 5, 0.9))).toBe(true);
  expect(sees(wall(2, 5, 0.7))).toBe(false);
});

import { Box3, type BufferAttribute } from "three";
import { expect, test } from "vitest";
import type { Zone } from "../../src/game/level";
import { buildMark } from "../../src/game/marks";

const zone: Zone = { name: "objective", min: [-4, 8, -3], max: [4, 11, 3] };

test("a mark stays just inside of its place, at any scale", () => {
  const { min, max } = new Box3().setFromObject(buildMark(zone, 2));
  for (const [axis, value] of min.toArray().entries()) {
    const start = 2 * zone.min[axis];
    expect(value).toBeGreaterThan(start);
    expect(value).toBeLessThan(start + 0.1);
  }
  for (const axis of [0, 2]) {
    const end = 2 * zone.max[axis];
    expect(max.toArray()[axis]).toBeLessThan(end);
    expect(max.toArray()[axis]).toBeGreaterThan(end - 0.1);
  }
  // The curtain does not hide who stands in there.
  expect(max.y).toBeLessThan(2 * zone.min[1] + 1.5);
});

test("the curtain of a mark fades out at its top", () => {
  const { attributes } = buildMark(zone, 1).geometry;
  const position = attributes.position as BufferAttribute;
  const color = attributes.color as BufferAttribute;
  for (let i = 0; i < position.count; i++) {
    const isTop = position.getY(i) > zone.min[1] + 1;
    expect(color.getW(i) === 0).toBe(isTop);
  }
});

import { LineGeometry } from "three/addons/lines/LineGeometry.js";
import { LineMaterial } from "three/addons/lines/LineMaterial.js";

/**
 * A circle of radius 1 around the origin, facing along z. It starts at the top and
 * goes round clockwise, for an arc of only its first instances.
 */
export function circleGeometry(sides: number): LineGeometry {
  const points = Array.from({ length: sides + 1 }, (_, i) => {
    const angle = (2 * Math.PI * i) / sides;
    return [Math.sin(angle), Math.cos(angle), 0];
  });
  return new LineGeometry().setPositions(points.flat());
}

/** A line of `linewidth` pixels that is drawn over everything. */
export function overlayMaterial(
  color: number | string,
  linewidth: number,
): LineMaterial {
  return new LineMaterial({
    color,
    linewidth,
    transparent: true,
    depthTest: false,
  });
}

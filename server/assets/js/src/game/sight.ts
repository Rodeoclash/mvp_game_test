import { type Object3D, Raycaster, Vector3 } from "three";

// Where a body is looked at: shares of its radius to the right, and of its height. The
// ends are round, so they have no sides.
const POINTS = [
  [0, 0.95],
  [0, 0.6],
  [-0.95, 0.65],
  [0.95, 0.65],
  [-0.95, 0.35],
  [0.95, 0.35],
  [0, 0.3],
  [0, 0.05],
];

/**
 * Tells whether any part of a body can be seen on the screen, for what is drawn next to
 * the body and may stand out over a cover that hides it. Who is seen in the rules of the
 * game is up to the simulation.
 */
export class Sight {
  readonly #ray = new Raycaster();
  readonly #side = new Vector3();
  readonly #point = new Vector3();

  /** `feet` is where the body stands. Only what is in `solids` hides it. */
  sees(
    eye: Vector3,
    feet: Vector3,
    size: { playerRadius: number; playerHeight: number },
    solids: Object3D[],
  ): boolean {
    const { playerRadius, playerHeight } = size;
    // To the right on the screen.
    this.#side.set(eye.z - feet.z, 0, feet.x - eye.x).normalize();
    return POINTS.some(([right, up]) => {
      this.#point.copy(feet).addScaledVector(this.#side, right * playerRadius);
      this.#point.y += up * playerHeight;
      const direction = this.#ray.ray.direction.subVectors(this.#point, eye);
      this.#ray.far = direction.length();
      this.#ray.ray.origin.copy(eye);
      direction.normalize();
      return this.#ray.intersectObjects(solids, false).length === 0;
    });
  }
}

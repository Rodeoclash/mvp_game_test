import {
  BoxGeometry,
  Group,
  IcosahedronGeometry,
  Mesh,
  MeshBasicMaterial,
  MeshLambertMaterial,
} from "three";

const METAL_COLOR = 0x2a3038;
const GRIP_COLOR = 0x59626e;
const FLASH_COLOR = 0xfff3b0;
const FLASH_TICKS = 2;
const KICK_TICKS = 5;
const KICK_METRES = 0.05;
const KICK_RADIANS = 0.05;

/** Width, height and length, then the centre, of each box, in metres. */
type Part = [size: [number, number, number], at: [number, number, number]];

const METAL: Part[] = [
  // The body, the barrel, and the sights.
  [
    [0.06, 0.09, 0.34],
    [0, 0, -0.1],
  ],
  [
    [0.028, 0.028, 0.2],
    [0, 0.015, -0.37],
  ],
  [
    [0.012, 0.03, 0.012],
    [0, 0.055, -0.45],
  ],
  [
    [0.03, 0.025, 0.04],
    [0, 0.055, -0.02],
  ],
];
const GRIPS: Part[] = [
  // The grip, the magazine, and the stock.
  [
    [0.045, 0.13, 0.05],
    [0, -0.1, 0.03],
  ],
  [
    [0.04, 0.17, 0.06],
    [0, -0.12, -0.14],
  ],
  [
    [0.045, 0.075, 0.2],
    [0, -0.015, 0.17],
  ],
];

/** Where bullets come out of the model below. */
export const MUZZLE_Z = -0.47;

/** A submachine gun that points along negative z, held at the origin. */
export function gunModel(): Group {
  const gun = new Group();
  for (const [parts, color] of [
    [METAL, METAL_COLOR],
    [GRIPS, GRIP_COLOR],
  ] as const) {
    const material = new MeshLambertMaterial({ color });
    for (const [size, at] of parts) {
      const part = new Mesh(new BoxGeometry(...size), material);
      part.position.set(...at);
      gun.add(part);
    }
  }
  return gun;
}

/** The gun in the hands of the user, relative to the camera. */
export class HeldGun {
  readonly group = new Group();
  readonly #gun = gunModel();
  readonly #flash = new Mesh(
    new IcosahedronGeometry(0.06),
    new MeshBasicMaterial({ color: FLASH_COLOR }),
  );

  /** `x`, `y` and `z` are where the muzzle is. */
  constructor(x: number, y: number, z: number) {
    this.group.position.set(x, y, z - MUZZLE_Z);
    this.#flash.position.z = MUZZLE_Z - 0.04;
    this.#gun.add(this.#flash);
    this.group.add(this.#gun);
  }

  /** `shotAge` is the ticks since the latest shot, or `null` for none. */
  update(shotAge: number | null): void {
    const kick = shotAge === null ? 0 : Math.max(0, 1 - shotAge / KICK_TICKS);
    this.#gun.position.z = KICK_METRES * kick;
    this.#gun.rotation.x = KICK_RADIANS * kick;
    this.#flash.visible = shotAge !== null && shotAge < FLASH_TICKS;
  }

  get isFlashing(): boolean {
    return this.#flash.visible;
  }
}

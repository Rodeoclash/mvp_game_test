import {
  BackSide,
  BoxGeometry,
  CapsuleGeometry,
  CircleGeometry,
  ConeGeometry,
  CylinderGeometry,
  Group,
  type Material,
  Mesh,
  MeshBasicMaterial,
  MeshLambertMaterial,
  type Sprite,
  Vector3,
} from "three";
import type { Vec3 } from "../wire";
import { Billboard } from "./billboard";
import { gunModel } from "./gun";
import type { Body } from "./playback";
import { tintOf } from "./tint";

const RADIANS_PER_CENTIDEGREE = Math.PI / 18_000;
const VISOR_COLOR = 0x10151c;
const ARROW_COLOR = 0x10151c;
// As in the legend of the timeline.
const BURST_COLOR = 0x25e6ff;
const HALO_WIDTH = 0.2;
// Metres from the eye down to the gun, and share of the radius to its side.
const GUN_DROP = 0.3;
const GUN_SIDE = 1.1;
// The arrow of a moving player reaches to where it would be this much later.
const ARROW_SECONDS = 0.3;
const MIN_ARROW_SPEED = 0.2;
const LABEL_WIDTH = 256;
const LABEL_HEIGHT = 72;
const LABEL_PADDING = 8;
// Share of half the screen's width, at any distance.
const LABEL_SCALE = 0.14;

export interface BodyOptions {
  playerRadius: number;
  playerHeight: number;
  playerHealth: number;
  eyeHeight: number;
}

/**
 * Another player: a tinted capsule with a visor, a gun, a name and a health bar. A halo
 * shows when it moves in a burst.
 */
export class BodyModel {
  readonly group = new Group();
  readonly #turning = new Group();
  readonly #gun = gunModel();
  readonly #halo: Mesh;
  readonly #label: Label;
  readonly #arrow: Arrow;

  /** Whether the name shows. */
  get isNamed(): boolean {
    return this.group.visible && this.#label.sprite.visible;
  }

  constructor(player: number, name: string, options: BodyOptions) {
    const { playerRadius: radius, playerHeight: height, eyeHeight } = options;
    const tint = tintOf(player);
    const capsule = new Mesh(
      new CapsuleGeometry(radius, height - 2 * radius, 8, 24),
      new MeshLambertMaterial({ color: tint }),
    );
    capsule.position.y = height / 2;
    const visor = new Mesh(
      new BoxGeometry(1.5 * radius, 0.4 * radius, 0.8 * radius),
      new MeshBasicMaterial({ color: VISOR_COLOR }),
    );
    visor.position.set(0, eyeHeight, -0.7 * radius);
    // Points ahead on the ground, to be seen from behind as well.
    const pointer = new Mesh(
      new CircleGeometry(0.8 * radius, 3)
        .rotateZ(Math.PI / 2)
        .rotateX(-Math.PI / 2),
      new MeshBasicMaterial({ color: tint }),
    );
    pointer.position.set(0, 0.04, -1.7 * radius);
    this.#gun.position.set(GUN_SIDE * radius, eyeHeight - GUN_DROP, -radius);
    // To be made out from far away.
    this.#gun.scale.setScalar(1.6);
    this.#turning.add(capsule, visor, pointer, this.#gun);

    // Only its far side is drawn, so that it surrounds the body.
    this.#halo = new Mesh(
      new CapsuleGeometry(radius + HALO_WIDTH, height - 2 * radius, 8, 24),
      new MeshBasicMaterial({ color: BURST_COLOR, side: BackSide }),
    );
    this.#halo.position.y = height / 2;

    this.#label = new Label(name, options.playerHealth);
    this.#label.sprite.position.y = height + 0.15;
    this.#arrow = new Arrow(radius);
    this.#arrow.group.position.y = height / 2;
    this.group.add(
      this.#turning,
      this.#halo,
      this.#label.sprite,
      this.#arrow.group,
    );
  }

  /**
   * A player without a `body` is not drawn. `velocity` is only given for a
   * frozen one, to say where it was going. `isSeen` tells whether the user sees any of
   * a body that stands there: the name goes with it.
   */
  update(
    body: Body | undefined,
    velocity: Vec3 | null,
    isSeen: (feet: Vector3) => boolean,
  ): void {
    this.group.visible = body?.alive ?? false;
    if (!body?.alive) return;
    const { pose, health, isBurst = false } = body;
    this.group.position.set(pose.x, pose.y, pose.z);
    this.#turning.rotation.y = pose.yaw * RADIANS_PER_CENTIDEGREE;
    this.#gun.rotation.x = pose.pitch * RADIANS_PER_CENTIDEGREE;
    this.#halo.visible = isBurst;
    this.#label.sprite.visible = isSeen(this.group.position);
    this.#label.update(health);
    this.#arrow.update(velocity);
  }

  dispose(): void {
    this.#label.dispose();
    this.group.traverse((object) => {
      if (object instanceof Mesh) {
        object.geometry.dispose();
        (object.material as Material).dispose();
      }
    });
  }
}

/** An arrow from the middle of a body towards where it is heading. */
class Arrow {
  readonly group = new Group();
  readonly #start: number;
  readonly #shaft: Mesh;
  readonly #head: Mesh;
  readonly #direction = new Vector3();
  readonly #target = new Vector3();

  constructor(start: number) {
    this.#start = start;
    const material = new MeshBasicMaterial({ color: ARROW_COLOR });
    const alongZ = Math.PI / 2;
    this.#shaft = new Mesh(
      new CylinderGeometry(0.08, 0.08, 1).rotateX(alongZ).translate(0, 0, 0.5),
      material,
    );
    this.#head = new Mesh(
      new ConeGeometry(0.25, 0.5, 16).rotateX(alongZ),
      material,
    );
    this.group.add(this.#shaft, this.#head);
  }

  update(velocity: Vec3 | null): void {
    this.group.visible = false;
    if (!velocity) return;
    this.#direction.set(velocity.x, velocity.y, velocity.z);
    const speed = this.#direction.length();
    if (speed < MIN_ARROW_SPEED) return;
    this.group.visible = true;
    const length = this.#start + speed * ARROW_SECONDS;
    this.#shaft.scale.z = length;
    this.#head.position.z = length;
    this.group.getWorldPosition(this.#target).add(this.#direction);
    this.group.lookAt(this.#target);
  }
}

/** The name and health of a body. */
class Label {
  readonly #billboard = new Billboard(LABEL_WIDTH, LABEL_HEIGHT, LABEL_SCALE);
  readonly #name: string;
  readonly #fullHealth: number;
  #drawnHealth: number | null = null;

  constructor(name: string, fullHealth: number) {
    this.#name = name;
    this.#fullHealth = fullHealth;
  }

  get sprite(): Sprite {
    return this.#billboard.sprite;
  }

  update(health: number): void {
    if (health === this.#drawnHealth) return;
    this.#drawnHealth = health;
    this.#billboard.draw((context) => {
      context.fillStyle = "#10151c";
      context.fillRect(0, 0, LABEL_WIDTH, LABEL_HEIGHT);
      context.fillStyle = "#ffffff";
      context.font = "bold 36px sans-serif";
      context.textAlign = "center";
      context.textBaseline = "middle";
      const width = LABEL_WIDTH - 2 * LABEL_PADDING;
      // Squeezes a long name.
      context.fillText(this.#name, LABEL_WIDTH / 2, 25, width);
      const share = health / this.#fullHealth;
      context.fillStyle = "#5a2020";
      context.fillRect(LABEL_PADDING, 48, width, 16);
      context.fillStyle = share > 0.5 ? "#3fe06f" : "#ffb02e";
      context.fillRect(LABEL_PADDING, 48, width * share, 16);
    });
  }

  dispose(): void {
    this.#billboard.dispose();
  }
}

import {
  BoxGeometry,
  type BufferGeometry,
  Group,
  IcosahedronGeometry,
  Mesh,
  MeshBasicMaterial,
  type MeshBasicMaterialParameters,
  type PerspectiveCamera,
  Vector3,
} from "three";
import type { Vec3 } from "../wire";
import type { PastEvent, Tracer } from "./playback";

const TRACER_LENGTH = 1.5;
// Bullets leave from the eye, where the user would look along them. Those of
// the user are drawn from beside the camera, and join their true path here.
const JOIN_DISTANCE = 10;
const MUZZLE = new Vector3(0.22, -0.2, 0);
const FLASH_POSITION = new Vector3(0.3, -0.27, -0.9);
// Smallest sizes on screen: metres for each metre of distance.
const MIN_TRACER_WIDTH = 0.005;
const IMPACT_SIZE = 0.006;
const FLASH_TICKS = 2;
const BURST_TICKS = 12;

/** Bullets in flight, and the marks of shots, hits and impacts. */
export class Effects {
  readonly group = new Group();
  readonly #tracers = this.#pool(
    // From the origin towards positive z.
    new BoxGeometry(1, 1, 1).translate(0, 0, 0.5),
    { color: 0xffe14d },
  );
  readonly #flashes = this.#pool(new IcosahedronGeometry(0.07), {
    color: 0xfff3b0,
  });
  readonly #impacts = this.#pool(new IcosahedronGeometry(1, 1), {
    color: 0x1b1f26,
  });
  // Drawn over the body that was hit.
  readonly #hits = this.#pool(new IcosahedronGeometry(1), {
    color: 0xffffff,
    transparent: true,
    opacity: 0.85,
    depthTest: false,
  });
  readonly #kills = this.#pool(new IcosahedronGeometry(1), {
    color: 0xff2a2a,
    transparent: true,
    opacity: 0.85,
    depthTest: false,
  });
  readonly #head = new Vector3();
  readonly #tail = new Vector3();
  readonly #heading = new Vector3();
  readonly #offset = new Vector3();

  /**
   * `player` is the user, whose eye is at the camera. While planning, only the
   * bullets are drawn, where they are.
   */
  update(
    camera: PerspectiveCamera,
    player: number,
    tracers: readonly Tracer[],
    events: readonly PastEvent[],
    planning: boolean,
  ): void {
    this.#tracers.begin();
    for (const tracer of tracers) {
      this.#drawTracer(camera, tracer, tracer.owner === player && !planning);
    }
    this.#tracers.end();

    const pools = [this.#flashes, this.#impacts, this.#hits, this.#kills];
    for (const pool of pools) pool.begin();
    for (const { event, age } of planning ? [] : events) {
      if (event.kind === "shot") {
        if (age >= FLASH_TICKS) continue;
        const flash = this.#flashes.next();
        if (event.owner === player) {
          flash.position.copy(FLASH_POSITION);
          camera.localToWorld(flash.position);
        } else {
          place(flash, event.point);
        }
      } else if (event.kind === "impact") {
        const mark = place(this.#impacts.next(), event.point);
        const distance = mark.position.distanceTo(camera.position);
        mark.scale.setScalar(IMPACT_SIZE * distance);
      } else if (age < BURST_TICKS) {
        const pool = event.killed ? this.#kills : this.#hits;
        const burst = place(pool.next(), event.point);
        const size = event.killed ? 0.45 : 0.18;
        burst.scale.setScalar(size * (1 - age / BURST_TICKS));
      }
    }
    for (const pool of pools) pool.end();
  }

  #drawTracer(
    camera: PerspectiveCamera,
    { pos, heading }: Tracer,
    fromCamera: boolean,
  ): void {
    this.#heading.set(heading.x, heading.y, heading.z).normalize();
    this.#head.set(pos.x, pos.y, pos.z);
    const distance = this.#head.distanceTo(camera.position);
    const length = fromCamera
      ? Math.min(TRACER_LENGTH, distance)
      : TRACER_LENGTH;
    this.#tail.copy(this.#head).addScaledVector(this.#heading, -length);
    if (fromCamera) {
      this.#shift(camera, this.#head, distance);
      this.#shift(camera, this.#tail, distance - length);
    }
    const mesh = this.#tracers.next();
    mesh.position.copy(this.#tail);
    mesh.lookAt(this.#head);
    const width = Math.max(0.03, MIN_TRACER_WIDTH * distance);
    mesh.scale.set(width, width, this.#head.distanceTo(this.#tail));
  }

  #shift(camera: PerspectiveCamera, point: Vector3, distance: number): void {
    const share = Math.max(0, 1 - distance / JOIN_DISTANCE);
    this.#offset.copy(MUZZLE).applyQuaternion(camera.quaternion);
    point.addScaledVector(this.#offset, share);
  }

  #pool(geometry: BufferGeometry, material: MeshBasicMaterialParameters): Pool {
    return new Pool(this.group, geometry, new MeshBasicMaterial(material));
  }
}

/** Meshes that are kept from frame to frame, as many as were ever needed. */
class Pool {
  readonly #parent: Group;
  readonly #geometry: BufferGeometry;
  readonly #material: MeshBasicMaterial;
  readonly #meshes: Mesh[] = [];
  #used = 0;

  constructor(
    parent: Group,
    geometry: BufferGeometry,
    material: MeshBasicMaterial,
  ) {
    this.#parent = parent;
    this.#geometry = geometry;
    this.#material = material;
  }

  begin(): void {
    this.#used = 0;
  }

  next(): Mesh {
    let mesh = this.#meshes[this.#used];
    if (!mesh) {
      mesh = new Mesh(this.#geometry, this.#material);
      this.#meshes.push(mesh);
      this.#parent.add(mesh);
    }
    mesh.visible = true;
    this.#used += 1;
    return mesh;
  }

  /** Hides what was not asked for since `begin`. */
  end(): void {
    for (let i = this.#used; i < this.#meshes.length; i++) {
      this.#meshes[i].visible = false;
    }
  }
}

function place(mesh: Mesh, { x, y, z }: Vec3): Mesh {
  mesh.position.set(x, y, z);
  return mesh;
}

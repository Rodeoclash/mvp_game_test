import {
  type BufferGeometry,
  type Group,
  Mesh,
  type MeshBasicMaterial,
} from "three";
import type { Vec3 } from "../wire";

/** Meshes that are kept from frame to frame, as many as were ever needed. */
export class Pool {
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

export function place(mesh: Mesh, { x, y, z }: Vec3): Mesh {
  mesh.position.set(x, y, z);
  return mesh;
}

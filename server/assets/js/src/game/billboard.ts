import {
  CanvasTexture,
  Sprite,
  SpriteMaterial,
  type SpriteMaterialParameters,
  SRGBColorSpace,
} from "three";

/** A picture that faces the camera, the same size at any distance. */
export class Billboard {
  readonly sprite: Sprite;
  readonly #context: CanvasRenderingContext2D;
  readonly #texture: CanvasTexture;

  /**
   * `width` and `height` are the pixels to draw on, and `scale` is the share of
   * half the screen's width. The position is that of the lower edge.
   */
  constructor(
    width: number,
    height: number,
    scale: number,
    material: SpriteMaterialParameters = {},
  ) {
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("no 2D canvas context");
    this.#context = context;
    this.#texture = new CanvasTexture(canvas);
    this.#texture.colorSpace = SRGBColorSpace;
    this.sprite = new Sprite(
      new SpriteMaterial({
        map: this.#texture,
        sizeAttenuation: false,
        depthWrite: false,
        ...material,
      }),
    );
    this.sprite.center.set(0.5, 0);
    this.sprite.scale.set(scale, (scale * height) / width, 1);
  }

  draw(paint: (context: CanvasRenderingContext2D) => void): void {
    paint(this.#context);
    this.#texture.needsUpdate = true;
  }

  dispose(): void {
    this.#texture.dispose();
    this.sprite.material.dispose();
  }
}

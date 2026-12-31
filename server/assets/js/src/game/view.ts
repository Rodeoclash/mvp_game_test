import {
  BufferAttribute,
  BufferGeometry,
  CanvasTexture,
  Color,
  CylinderGeometry,
  DirectionalLight,
  DoubleSide,
  DynamicDrawUsage,
  type Group,
  HemisphereLight,
  type Light,
  Line,
  LineBasicMaterial,
  MathUtils,
  Mesh,
  MeshBasicMaterial,
  PerspectiveCamera,
  Points,
  PointsMaterial,
  Raycaster,
  RepeatWrapping,
  RingGeometry,
  Scene,
  SRGBColorSpace,
  Vector3,
  WebGLRenderer,
} from "three";
import type { Pose, Vec3 } from "../wire";
import { BodyModel, type BodyOptions } from "./bodies";
import { type EffectOptions, Effects } from "./effects";
import { type GrenadeOptions, Grenades } from "./grenades";
import { HeldGun } from "./gun";
import {
  buildLevel,
  disposeLevel,
  type LevelMap,
  type LevelTextures,
} from "./level";
import { Marks } from "./marks";
import { shotAge } from "./playback";
import type { Session } from "./session";
import { Sight } from "./sight";
import { type TrailOptions, Trails } from "./trails";
import { ZoneCone } from "./zone";

const SKY_COLOR = 0xb9c7d6;
const PATH_COLOR = 0xff4fa3;
const START_COLOR = 0x18c7ff;
// Height of the path and the marker over the ground, to keep them visible.
const PATH_LIFT = 0.04;
// Where the muzzle is for the camera. Bullets of the user come from there, see
// `effects.ts`.
const MUZZLE = [0.32, -0.2, -0.9] as const;
const RADIANS_PER_CENTIDEGREE = Math.PI / 18_000;

export interface ViewOptions
  extends BodyOptions,
    EffectOptions,
    GrenadeOptions,
    TrailOptions {
  arenaScale: number;
  /** Horizontal field of view in degrees. */
  fov: number;
  ticksPerSlice: number;
  /** Whether the places that matter to the sides are marked. */
  showsMarks: boolean;
  /** The index of the user, who is never seen. */
  player: number;
  /** By player index, for everyone in the match. */
  names: readonly string[];
}

/** Draws the session in first person. */
export class View {
  readonly #renderer: WebGLRenderer;
  readonly #textures: LevelTextures;
  readonly #scene = new Scene();
  readonly #canvas: HTMLCanvasElement;
  readonly #camera = new PerspectiveCamera(60, 1, 0.05, 1000);
  // Drawn over the rest, so that the gun is never inside of a wall.
  readonly #handScene = new Scene();
  readonly #handCamera = new PerspectiveCamera(60, 1, 0.05, 10);
  readonly #gun = new HeldGun(...MUZZLE);
  readonly #path = new PathLine();
  readonly #marker = startMarker();
  readonly #zone = new ZoneCone();
  readonly #effects = new Effects();
  readonly #trails = new Trails();
  readonly #marks = new Marks();
  readonly #grenades = new Grenades((point) => this.#groundBelow(point));
  readonly #down = new Raycaster(new Vector3(), new Vector3(0, -1, 0));
  readonly #sight = new Sight();
  // By player index, without the user.
  readonly #bodies = new Map<number, BodyModel>();
  #options: ViewOptions | null = null;
  #level: Group | null = null;
  // The parts of the level without their edges.
  #solids: Mesh[] = [];

  constructor(canvas: HTMLCanvasElement) {
    this.#canvas = canvas;
    this.#renderer = new WebGLRenderer({ canvas, antialias: true });
    this.#renderer.autoClear = false;
    const anisotropy = this.#renderer.capabilities.getMaxAnisotropy();
    this.#textures = {
      grid: metreTexture(anisotropy, paintGrid),
      grain: metreTexture(anisotropy, paintGrain),
    };
    this.#camera.rotation.order = "YXZ";
    this.#scene.background = new Color(SKY_COLOR);
    this.#handScene.add(...lights(), this.#gun.group);
    this.#scene.add(
      ...lights(),
      this.#path.line,
      this.#path.dots,
      this.#marker,
      this.#zone.group,
      this.#effects.group,
      this.#trails.group,
      this.#grenades.group,
      this.#marks.group,
    );
    window.addEventListener("resize", () => this.#resize());
  }

  /** Builds the level of `map` and the players, for a new session. */
  load(map: LevelMap, options: ViewOptions): void {
    if (this.#level) {
      this.#scene.remove(this.#level);
      disposeLevel(this.#level);
    }
    this.#options = options;
    this.#level = buildLevel(map, options.arenaScale, this.#textures);
    this.#scene.add(this.#level);
    const zones = options.showsMarks ? map.zones : undefined;
    this.#marks.load(zones ?? [], options.arenaScale);
    this.#solids = this.#level.children.filter((part) => part instanceof Mesh);
    this.#effects.load(options);
    this.#trails.load(options);
    this.#grenades.load(options);
    for (const model of this.#bodies.values()) {
      this.#scene.remove(model.group);
      model.dispose();
    }
    this.#bodies.clear();
    for (const [player, name] of options.names.entries()) {
      if (player === options.player) continue;
      const model = new BodyModel(player, name, options);
      this.#bodies.set(player, model);
      this.#scene.add(model.group);
    }
    this.#path.reserve(options.ticksPerSlice + 1);
    this.#resize();
  }

  draw(session: Session): void {
    const options = this.#options;
    if (!options) return;
    const { x, y, z, yaw, pitch } = session.pose;
    this.#camera.position.set(x, y + options.eyeHeight, z);
    this.#camera.rotation.set(
      pitch * RADIANS_PER_CENTIDEGREE,
      yaw * RADIANS_PER_CENTIDEGREE,
      0,
    );
    this.#camera.updateMatrixWorld();

    const planning = session.phase === "planning";
    const { player: user, bodies, velocities, tracers, events, zone } = session;
    const isSeen = (feet: Vector3) =>
      this.#sight.sees(this.#camera.position, feet, options, this.#solids);
    for (const [player, model] of this.#bodies) {
      model.update(bodies[player], velocities?.[player] ?? null, isSeen);
    }
    this.#zone.update(this.#camera.position, zone);
    this.#effects.update(this.#camera, user, tracers, events, planning);
    this.#grenades.update(this.#camera, session);
    this.#trails.update(session.trails);
    this.#marks.update(this.#camera.position);
    this.#gun.group.visible = bodies[user]?.alive ?? false;
    this.#gun.update(planning ? null : shotAge(events, user));
    this.#path.visible = planning;
    this.#marker.visible = planning;
    if (planning) {
      const { path } = session.slice;
      this.#path.update(path);
      this.#marker.position.set(path[0].x, path[0].y + PATH_LIFT, path[0].z);
    }
    this.#renderer.clear();
    this.#renderer.render(this.#scene, this.#camera);
    this.#renderer.clearDepth();
    this.#renderer.render(this.#handScene, this.#handCamera);
    this.#describe(session.pose);
  }

  /** Says on the canvas what can only be seen there, for tests. */
  #describe({ yaw, pitch }: Pose): void {
    const { arc } = this.#grenades;
    const text = ({ x, y, z }: Vec3) =>
      [x, y, z].map((value) => value.toFixed(3)).join(" ");
    const facts = {
      view: `${(yaw / 100).toFixed(2)} ${(pitch / 100).toFixed(2)}`,
      arcStart: arc ? text(arc.start) : "",
      arcEnd: arc ? text(arc.end) : "",
      arcMark: arc ? this.#onScreen(arc.end) : "",
      arcPoints: String(arc?.points ?? 0),
      // The player, the start, the end, whether it died there, and the tick that it
      // begins at, of each.
      trails: this.#trails.drawn
        .map(({ player, firstTick, path, died }) =>
          [
            player,
            text(path[0]),
            text(path[path.length - 1]),
            Number(died),
            firstTick,
          ].join(" "),
        )
        .join(", "),
      firing: String(this.#gun.isFlashing),
      // The players whose names show.
      named: [...this.#bodies]
        .filter(([, model]) => model.isNamed)
        .map(([player]) => player)
        .join(" "),
      armMeter: this.#zone.meter?.toFixed(3) ?? "",
      marks: this.#marks.names.join(" "),
    };
    for (const [key, value] of Object.entries(facts)) {
      if (this.#canvas.dataset[key] !== value) {
        this.#canvas.dataset[key] = value;
      }
    }
  }

  /** Where `point` is on the screen, in pixels, or nothing if it is not there. */
  #onScreen({ x, y, z }: Vec3): string {
    const { clientWidth, clientHeight } = this.#canvas;
    const at = new Vector3(x, y, z).project(this.#camera);
    if (Math.abs(at.x) > 1 || Math.abs(at.y) > 1 || at.z > 1) return "";
    const pixels = [
      ((1 + at.x) / 2) * clientWidth,
      ((1 - at.y) / 2) * clientHeight,
    ];
    return pixels.map((value) => value.toFixed(1)).join(" ");
  }

  /** The height of the level under `point`, or of itself if there is none. */
  #groundBelow({ x, y, z }: Vec3): number {
    this.#down.ray.origin.set(x, y, z);
    return this.#down.intersectObjects(this.#solids)[0]?.point.y ?? y;
  }

  #resize(): void {
    if (!this.#options) return;
    const { innerWidth, innerHeight, devicePixelRatio } = window;
    const aspect = innerWidth / innerHeight;
    const halfWidth = Math.tan(MathUtils.degToRad(this.#options.fov / 2));
    for (const camera of [this.#camera, this.#handCamera]) {
      camera.aspect = aspect;
      // Three.js wants the vertical field of view.
      camera.fov = MathUtils.radToDeg(2 * Math.atan(halfWidth / aspect));
      camera.updateProjectionMatrix();
    }
    this.#renderer.setPixelRatio(devicePixelRatio);
    this.#renderer.setSize(innerWidth, innerHeight, false);
  }
}

function lights(): Light[] {
  const sun = new DirectionalLight(0xffffff, 1.6);
  sun.position.set(0.5, 1, 0.3);
  return [new HemisphereLight(0xffffff, 0x8b8f99, 2), sun];
}

/** The ghost's path: a line with a dot per tick, so spacing shows speed. */
class PathLine {
  readonly line: Line;
  readonly dots: Points;
  readonly #geometry = new BufferGeometry();
  #drawn: readonly Pose[] = [];
  #drawnCount = 0;

  constructor() {
    this.line = new Line(
      this.#geometry,
      new LineBasicMaterial({ color: PATH_COLOR }),
    );
    this.dots = new Points(
      this.#geometry,
      new PointsMaterial({ color: PATH_COLOR, size: 0.07 }),
    );
    // The bounds would need recomputing on every tick.
    this.line.frustumCulled = false;
    this.dots.frustumCulled = false;
  }

  set visible(visible: boolean) {
    this.line.visible = visible;
    this.dots.visible = visible;
  }

  reserve(count: number): void {
    this.#geometry.dispose();
    const position = new BufferAttribute(new Float32Array(3 * count), 3);
    position.setUsage(DynamicDrawUsage);
    this.#geometry.setAttribute("position", position);
    this.#drawn = [];
    this.#drawnCount = 0;
  }

  update(path: readonly Pose[]): void {
    if (path !== this.#drawn) {
      this.#drawn = path;
      this.#drawnCount = 0;
    }
    if (path.length === this.#drawnCount) return;
    const { position } = this.#geometry.attributes;
    for (let i = this.#drawnCount; i < path.length; i++) {
      position.setXYZ(i, path[i].x, path[i].y + PATH_LIFT, path[i].z);
    }
    position.needsUpdate = true;
    this.#drawnCount = path.length;
    this.#geometry.setDrawRange(0, path.length);
  }
}

function startMarker(): Mesh {
  const material = new MeshBasicMaterial({
    color: START_COLOR,
    side: DoubleSide,
  });
  const ring = new RingGeometry(0.3, 0.4, 32).rotateX(-Math.PI / 2);
  const post = new CylinderGeometry(0.02, 0.02, 1).translate(0, 0.5, 0);
  const marker = new Mesh(ring, material);
  marker.add(new Mesh(post, material));
  return marker;
}

const TEXTURE_SIZE = 128;

/** A darker line along the edges. */
function paintGrid(context: CanvasRenderingContext2D): void {
  context.strokeStyle = "#9a9a9a";
  context.lineWidth = 6;
  context.strokeRect(0, 0, TEXTURE_SIZE, TEXTURE_SIZE);
}

/** Darker specks. */
function paintGrain(context: CanvasRenderingContext2D): void {
  const size = 4;
  for (let x = 0; x < TEXTURE_SIZE; x += size) {
    for (let y = 0; y < TEXTURE_SIZE; y += size) {
      const lightness = 72 + 28 * Math.random();
      context.fillStyle = `hsl(0 0% ${lightness}%)`;
      context.fillRect(x, y, size, size);
    }
  }
}

/** One square metre, which is white but for what `paint` adds. */
function metreTexture(
  anisotropy: number,
  paint: (context: CanvasRenderingContext2D) => void,
): CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = TEXTURE_SIZE;
  canvas.height = TEXTURE_SIZE;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("no 2D canvas context");
  context.fillStyle = "#ffffff";
  context.fillRect(0, 0, TEXTURE_SIZE, TEXTURE_SIZE);
  paint(context);

  const texture = new CanvasTexture(canvas);
  texture.wrapS = RepeatWrapping;
  texture.wrapT = RepeatWrapping;
  texture.colorSpace = SRGBColorSpace;
  texture.anisotropy = anisotropy;
  return texture;
}

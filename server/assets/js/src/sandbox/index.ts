import { fetchOk } from "../http";
import { loadSim } from "../sim";
import { byTestId } from "./dom";
import { Hud } from "./hud";
import { Keyboard } from "./input";
import { Session, type ZoneRefusal } from "./session";
import {
  checkPresentation,
  clearTuning,
  isRefusal,
  loadTuning,
  parseDummies,
  type Tuning,
  TuningPanel,
} from "./tuning";
import { View } from "./view";

// Trackpads send a stream of wheel events, a mouse one for each notch.
const WHEEL_STEP_MS = 40;

const LEFT_BUTTON = 0;
const RIGHT_BUTTON = 2;

interface Game {
  session: Session;
  tuning: Tuning;
}

interface SandboxResponse {
  wasm_path: string;
  map_path: string;
  tuning: Tuning;
}

/** Runs the single-player sandbox in the page the server rendered in `root`. */
export async function runSandbox(root: HTMLElement): Promise<void> {
  try {
    await start(root);
  } catch (error) {
    const message = byTestId(root, "sandbox-error");
    message.textContent = `The sandbox failed to start: ${error}`;
    message.hidden = false;
  }
}

async function start(root: HTMLElement): Promise<void> {
  const response = await fetchOk("/api/sandbox");
  const { wasm_path, map_path, tuning }: SandboxResponse =
    await response.json();
  const [sim, mapBytes] = await Promise.all([
    loadSim(wasm_path),
    fetchOk(map_path).then((map) => map.arrayBuffer()),
  ]);
  const map = new Uint8Array(mapBytes);
  const canvas = byTestId<HTMLCanvasElement>(root, "view");
  const view = new View(canvas, JSON.parse(new TextDecoder().decode(map)));
  const hud = new Hud(root);
  const keyboard = new Keyboard();

  const initSim = (constants: Tuning["sim"]) =>
    sim.init(new TextEncoder().encode(JSON.stringify(constants)), map);

  // A failure leaves the game in `running` and its constants untouched.
  const begin = (current: Tuning, running?: Game): Game => {
    const { sim: constants, presentation } = current;
    checkPresentation(presentation);
    const dummies = parseDummies(current.dummies);
    initSim(constants);
    let session: Session;
    try {
      session = new Session(sim, {
        tickRate: constants.tick_rate,
        playbackSpeed: presentation.playback_speed,
        zone: {
          minRadius: constants.zone_min_radius,
          maxRadius: constants.zone_max_radius,
          resizeStep: presentation.zone_resize_step_m,
        },
        dummies,
      });
    } catch (error) {
      // There can be more dummies than places for them.
      if (running) initSim(running.tuning.sim);
      throw error;
    }
    view.load({
      arenaScale: constants.arena_scale,
      eyeHeight: constants.eye_height,
      fov: constants.fov_deg,
      playerRadius: constants.player_radius,
      playerHeight: constants.player_height,
      playerHealth: constants.player_health,
      ticksPerSlice: session.ticksPerSlice,
      playerCount: session.bodies.length,
    });
    return { session, tuning: current };
  };

  let current = loadTuning(tuning);
  let refused = "";
  let game: Game;
  try {
    game = begin(current);
  } catch (error) {
    // Saved edits can stop being valid when the simulation changes.
    if (!isRefusal(error)) throw error;
    refused = `Dropped the saved values: ${error.name}`;
    clearTuning();
    current = tuning;
    game = begin(current);
  }

  const panel = new TuningPanel(byTestId(root, "tuning-panel"), {
    defaults: tuning,
    current,
    apply: (edited) => {
      game = begin(edited, game);
      keyboard.clear();
    },
  });
  if (refused) {
    panel.isOpen = true;
    panel.showStatus(refused, true);
  }

  listen(canvas, panel, keyboard, hud, () => game);

  let previousTime = performance.now();
  const onFrame = (time: number) => {
    const seconds = Math.max(0, time - previousTime) / 1000;
    previousTime = time;
    const { session } = game;
    if (!panel.isOpen) {
      session.update(seconds, () => keyboard.poll());
      // A tap during playback is not meant for the plan that follows.
      if (session.phase !== "planning") keyboard.clearTaps();
    }
    view.draw(session);
    const { tick_rate, player_health } = game.tuning.sim;
    hud.update(session, tick_rate, player_health);
    requestAnimationFrame(onFrame);
  };
  requestAnimationFrame(onFrame);
}

function listen(
  canvas: HTMLCanvasElement,
  panel: TuningPanel,
  keyboard: Keyboard,
  hud: Hud,
  game: () => Game,
): void {
  let wasLocked = false;
  const isLocked = () => document.pointerLockElement === canvas;
  const report = (refusal: ZoneRefusal | null) => {
    if (refusal) hud.refuse(refusal);
  };

  const togglePanel = () => {
    keyboard.clear();
    panel.isOpen = !panel.isOpen;
    if (panel.isOpen) {
      wasLocked = isLocked();
      document.exitPointerLock();
    } else {
      // Otherwise Space and Enter would still press the panel's buttons.
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      if (wasLocked) lockPointer(canvas);
    }
  };

  // Each clears the keys, so one held down has to be pressed again and does
  // not spend time from the new plan.
  const commands: Record<string, () => void> = {
    KeyR: () => game().session.rewind(),
    Enter: () => game().session.commit(),
    KeyV: () => game().session.replay(),
  };

  window.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.code === "Backquote") {
      event.preventDefault();
      if (!event.repeat) togglePanel();
      return;
    }
    if (panel.isOpen) return;
    // Leaves the held keys alone, as the mouse buttons do.
    if (event.code === "KeyE") {
      event.preventDefault();
      if (!event.repeat) report(game().session.reuseZone());
      return;
    }
    const command = commands[event.code];
    if (command) {
      event.preventDefault();
      if (event.repeat) return;
      command();
      keyboard.clear();
    } else if (
      event.repeat ? event.code === "Space" : keyboard.press(event.code)
    ) {
      // Stops Space from scrolling the page.
      event.preventDefault();
    }
  });
  window.addEventListener("keyup", (event) => keyboard.release(event.code));
  window.addEventListener("blur", () => keyboard.clear());

  canvas.addEventListener("click", () => {
    if (!isLocked()) lockPointer(canvas);
  });
  // The press that takes the lock comes before it, so it places no zone.
  canvas.addEventListener("mousedown", (event) => {
    if (!isLocked()) return;
    const { session } = game();
    if (event.button === LEFT_BUTTON) report(session.placeZone());
    else if (event.button === RIGHT_BUTTON) session.removeZone();
  });
  canvas.addEventListener("contextmenu", (event) => event.preventDefault());
  let lastWheelStep = Number.NEGATIVE_INFINITY;
  canvas.addEventListener(
    "wheel",
    (event) => {
      if (!isLocked()) return;
      event.preventDefault();
      if (event.deltaY === 0) return;
      if (event.timeStamp - lastWheelStep < WHEEL_STEP_MS) return;
      lastWheelStep = event.timeStamp;
      report(game().session.resizeZone(event.deltaY < 0 ? 1 : -1));
    },
    { passive: false },
  );
  document.addEventListener("pointerlockchange", () => {
    document.body.toggleAttribute("data-pointer-locked", isLocked());
  });
  document.addEventListener("mousemove", (event) => {
    if (!isLocked()) return;
    const { session, tuning } = game();
    const scale = tuning.presentation.mouse_sensitivity_cdeg_per_px;
    session.turn(-event.movementX * scale, -event.movementY * scale);
  });
}

async function lockPointer(canvas: HTMLCanvasElement): Promise<void> {
  try {
    await canvas.requestPointerLock();
  } catch {
    // Browsers refuse for a moment after Escape. The hint stays on screen and
    // the next click tries again.
  }
}

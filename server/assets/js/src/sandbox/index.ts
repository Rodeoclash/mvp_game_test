import { fetchOk } from "../http";
import { loadSim, SimError } from "../sim";
import { byTestId } from "./dom";
import { Hud } from "./hud";
import { Keyboard } from "./input";
import { Session } from "./session";
import {
  checkPresentation,
  clearTuning,
  loadTuning,
  PresentationError,
  type Tuning,
  TuningPanel,
} from "./tuning";
import { View } from "./view";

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

  // A failure leaves the running session and its constants untouched.
  const begin = (current: Tuning) => {
    checkPresentation(current.presentation);
    sim.init(new TextEncoder().encode(JSON.stringify(current.sim)), map);
    const session = new Session(sim, {
      tickRate: current.sim.tick_rate,
      playbackSpeed: current.presentation.playback_speed,
    });
    view.load({
      arenaScale: current.sim.arena_scale,
      eyeHeight: current.presentation.eye_height,
      fov: current.presentation.fov_deg,
      ticksPerSlice: session.ticksPerSlice,
    });
    return { session, tuning: current };
  };

  let current = loadTuning(tuning);
  let refused = "";
  let game: ReturnType<typeof begin>;
  try {
    game = begin(current);
  } catch (error) {
    // Saved edits can stop being valid when the simulation changes.
    if (!(error instanceof SimError || error instanceof PresentationError)) {
      throw error;
    }
    refused = `Dropped the saved values: ${error.name}`;
    clearTuning();
    current = tuning;
    game = begin(current);
  }

  const panel = new TuningPanel(byTestId(root, "tuning-panel"), {
    defaults: tuning,
    current,
    apply: (edited) => {
      game = begin(edited);
      keyboard.clear();
    },
  });
  if (refused) {
    panel.isOpen = true;
    panel.showStatus(refused, true);
  }

  listen(canvas, panel, keyboard, () => game);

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
    hud.update(session, game.tuning.sim.tick_rate);
    requestAnimationFrame(onFrame);
  };
  requestAnimationFrame(onFrame);
}

function listen(
  canvas: HTMLCanvasElement,
  panel: TuningPanel,
  keyboard: Keyboard,
  game: () => { session: Session; tuning: Tuning },
): void {
  let wasLocked = false;
  const isLocked = () => document.pointerLockElement === canvas;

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

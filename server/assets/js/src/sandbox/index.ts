import { byTestId } from "../game/dom";
import { Hud, PlayerRows } from "../game/hud";
import { isPointerLocked, Keyboard, listen, lockPointer } from "../game/input";
import { parseLevel } from "../game/level";
import type { Session } from "../game/session";
import { sessionOptions, viewOptions } from "../game/settings";
import { View } from "../game/view";
import { fetchBytes, fetchOk } from "../http";
import { loadSim } from "../sim";
import { SandboxSession } from "./driver";
import { feedLines, PLAYER } from "./dummies";
import {
  checkPresentation,
  clearTuning,
  isRefusal,
  loadTuning,
  parseDummies,
  type Tuning,
  TuningPanel,
} from "./tuning";

interface Game {
  session: Session;
  /** By player index. */
  names: readonly string[];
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
  const [sim, map] = await Promise.all([
    loadSim(wasm_path),
    fetchBytes(map_path),
  ]);
  const level = parseLevel(map);
  const canvas = byTestId<HTMLCanvasElement>(root, "view");
  const view = new View(canvas);
  const hud = new Hud(root, {
    feedLines,
    names: () => game.names,
    parts: [
      new PlayerRows(byTestId(root, "dummies"), {
        testId: "dummy",
        names: () => game.names,
      }),
    ],
  });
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
      session = new SandboxSession(sim, {
        ...sessionOptions(constants, presentation, PLAYER),
        dummies,
      });
    } catch (error) {
      // There can be more dummies than places for them.
      if (running) initSim(running.tuning.sim);
      throw error;
    }
    const names = ["You", ...dummies.map((_, i) => `Dummy ${i + 1}`)];
    view.load(level, viewOptions(constants, presentation, session, names));
    return { session, names, tuning: current };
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

  listenForPanel(canvas, panel, keyboard);
  listen(canvas, keyboard, {
    session: () => game.session,
    isPaused: () => panel.isOpen,
    mouseSensitivity: () =>
      game.tuning.presentation.mouse_sensitivity_cdeg_per_px,
    onEnter: () => game.session.commit(),
    onHelp: () => hud.toggleHelp(),
    onRefusal: (refusal) => hud.refuse(refusal),
  });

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
    hud.update(session, game.tuning.sim);
    requestAnimationFrame(onFrame);
  };
  requestAnimationFrame(onFrame);
}

/** Opens and closes the tuning panel with the backquote key. */
function listenForPanel(
  canvas: HTMLCanvasElement,
  panel: TuningPanel,
  keyboard: Keyboard,
): void {
  let wasLocked = false;
  window.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.code !== "Backquote") return;
    event.preventDefault();
    if (event.repeat) return;
    keyboard.clear();
    panel.isOpen = !panel.isOpen;
    if (panel.isOpen) {
      wasLocked = isPointerLocked(canvas);
      document.exitPointerLock();
    } else {
      // Otherwise Space and Enter would still press the panel's buttons.
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      if (wasLocked) lockPointer(canvas);
    }
  });
}

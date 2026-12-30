import type { Controls } from "./planning";
import type { Refusal, Session } from "./session";

// Trackpads send a stream of wheel events, a mouse one for each notch.
const WHEEL_STEP_MS = 40;

const LEFT_BUTTON = 0;
const RIGHT_BUTTON = 2;

const CONTROL_KEYS = new Set(["KeyW", "KeyA", "KeyS", "KeyD", "Space", "KeyF"]);

// They change nothing about a plan, so a replay goes on.
const WATCHING_KEYS = new Set(["KeyV", "KeyT", "KeyH"]);

/** The control keys, by position on the keyboard rather than by letter. */
export class Keyboard {
  readonly #held = new Set<string>();
  // Pressed since the last poll, so a tap between two ticks still counts.
  readonly #tapped = new Set<string>();

  /** Returns whether `code` is a control key. */
  press(code: string): boolean {
    if (!CONTROL_KEYS.has(code)) return false;
    this.#held.add(code);
    this.#tapped.add(code);
    return true;
  }

  release(code: string): void {
    this.#held.delete(code);
  }

  /** Forgets every key, so each has to be pressed again to count. */
  clear(): void {
    this.#held.clear();
    this.#tapped.clear();
  }

  /** Forgets keys that were tapped but are no longer held. */
  clearTaps(): void {
    this.#tapped.clear();
  }

  /** The controls for one tick. */
  poll(): Controls {
    const controls = {
      forward: this.#axis("KeyW", "KeyS"),
      strafe: this.#axis("KeyD", "KeyA"),
      jump: this.#isActive("Space"),
      wait: this.#isActive("KeyF"),
    };
    this.#tapped.clear();
    return controls;
  }

  #axis(positive: string, negative: string): number {
    return Number(this.#isActive(positive)) - Number(this.#isActive(negative));
  }

  #isActive(code: string): boolean {
    return this.#held.has(code) || this.#tapped.has(code);
  }
}

export interface InputOptions {
  /** The session that the input goes to, if there is one right now. */
  session(): Session | null;
  /** Whether the keys belong to something else, such as a form. */
  isPaused(): boolean;
  /** Centidegrees for each pixel that the mouse moves. */
  mouseSensitivity(): number;
  onEnter(): void;
  /** Shows or hides the keys. */
  onHelp(): void;
  onRefusal(refusal: Refusal): void;
}

/** Sends the mouse on `canvas` and the keys of the whole page to a session. */
export function listen(
  canvas: HTMLCanvasElement,
  keyboard: Keyboard,
  options: InputOptions,
): void {
  const { session } = options;
  const report = (refusal: Refusal | null | undefined) => {
    if (refusal) options.onRefusal(refusal);
  };

  // Each clears the keys, so one held down has to be pressed again and does
  // not spend time from the new plan.
  const commands: Record<string, () => void> = {
    KeyR: () => session()?.rewind(),
    Enter: () => options.onEnter(),
    KeyV: () => session()?.replay(),
  };

  // These leave the held keys alone, as the mouse buttons do.
  const actions: Record<string, () => Refusal | null | undefined> = {
    KeyE: () => session()?.reuseZone(),
    KeyG: () => session()?.toggleThrow(),
    KeyT: () => {
      session()?.toggleTrails();
      return null;
    },
    KeyH: () => {
      options.onHelp();
      return null;
    },
  };

  // The first input in a replay only ends it, so that nobody changes a plan that
  // is not on screen.
  const isPlanningKey = (code: string) =>
    !WATCHING_KEYS.has(code) &&
    (CONTROL_KEYS.has(code) || code in actions || code in commands);

  window.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    if (options.isPaused()) return;
    if (!event.repeat && isPlanningKey(event.code) && session()?.endReplay()) {
      event.preventDefault();
      return;
    }
    const action = actions[event.code];
    if (action) {
      event.preventDefault();
      if (!event.repeat) report(action());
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
      if (!event.repeat) report(session()?.walkRefusal);
      // Stops Space from scrolling the page.
      event.preventDefault();
    }
  });
  window.addEventListener("keyup", (event) => keyboard.release(event.code));
  window.addEventListener("blur", () => keyboard.clear());

  canvas.addEventListener("click", () => {
    if (!isPointerLocked(canvas)) lockPointer(canvas);
  });
  // The press that takes the lock comes before it, so it places nothing.
  canvas.addEventListener("mousedown", (event) => {
    if (!isPointerLocked(canvas)) return;
    if (session()?.endReplay()) return;
    if (event.button === LEFT_BUTTON) report(session()?.place());
    else if (event.button === RIGHT_BUTTON) report(session()?.takeBack());
  });
  canvas.addEventListener("contextmenu", (event) => event.preventDefault());
  let lastWheelStep = Number.NEGATIVE_INFINITY;
  canvas.addEventListener(
    "wheel",
    (event) => {
      if (!isPointerLocked(canvas)) return;
      event.preventDefault();
      if (event.deltaY === 0) return;
      if (event.timeStamp - lastWheelStep < WHEEL_STEP_MS) return;
      lastWheelStep = event.timeStamp;
      if (session()?.endReplay()) return;
      session()?.resizeZone(event.deltaY < 0 ? 1 : -1);
    },
    { passive: false },
  );
  document.addEventListener("pointerlockchange", () => {
    const isLocked = isPointerLocked(canvas);
    document.body.toggleAttribute("data-pointer-locked", isLocked);
  });
  document.addEventListener("mousemove", (event) => {
    if (!isPointerLocked(canvas)) return;
    const scale = options.mouseSensitivity();
    report(session()?.turn(-event.movementX * scale, -event.movementY * scale));
  });
}

export function isPointerLocked(canvas: HTMLCanvasElement): boolean {
  return document.pointerLockElement === canvas;
}

export async function lockPointer(canvas: HTMLCanvasElement): Promise<void> {
  try {
    await canvas.requestPointerLock();
  } catch {
    // Browsers refuse for a moment after Escape. The hint stays on screen and
    // the next click tries again.
  }
}

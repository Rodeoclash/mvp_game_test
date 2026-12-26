import type { Controls } from "./planning";

const CONTROL_KEYS = new Set(["KeyW", "KeyA", "KeyS", "KeyD", "Space", "KeyF"]);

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

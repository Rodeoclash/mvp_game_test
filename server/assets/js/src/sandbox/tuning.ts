import { SimError } from "../sim";
import { byTestId } from "./dom";

const STORAGE_KEY = "fps_game.sandbox.tuning";

type Constants = Record<string, number>;

/** The constants of a session. The keys are those of the server's config. */
export interface Tuning {
  sim: Constants;
  presentation: {
    playback_speed: number;
    eye_height: number;
    fov_deg: number;
    mouse_sensitivity_cdeg_per_px: number;
  };
}

/** A presentation constant that cannot be used. `name` says which. */
export class PresentationError extends Error {
  constructor(key: string) {
    super(`${key} is out of range`);
    this.name = `bad_presentation: ${key}`;
  }
}

/** The simulation checks its own constants. Nothing else checks these. */
export function checkPresentation(presentation: Tuning["presentation"]): void {
  for (const [key, value] of Object.entries(presentation)) {
    if (!Number.isFinite(value) || value <= 0) throw new PresentationError(key);
  }
  if (presentation.fov_deg >= 180) throw new PresentationError("fov_deg");
}

/** The defaults with this browser's saved edits applied. */
export function loadTuning(defaults: Tuning): Tuning {
  const saved = localStorage.getItem(STORAGE_KEY);
  if (saved === null) return defaults;
  const edits: Partial<Record<keyof Tuning, Constants>> = JSON.parse(saved);
  return mapGroups(
    defaults,
    (group, key, value) => edits[group]?.[key] ?? value,
  );
}

// Saves only what differs, so that new server defaults still come through.
function saveTuning(tuning: Tuning, defaults: Tuning): void {
  const edits = {
    sim: changed(tuning.sim, defaults.sim),
    presentation: changed(tuning.presentation, defaults.presentation),
  };
  localStorage.setItem(STORAGE_KEY, JSON.stringify(edits));
}

export function clearTuning(): void {
  localStorage.removeItem(STORAGE_KEY);
}

function changed(values: Constants, defaults: Constants): Constants {
  return Object.fromEntries(
    Object.entries(values).filter(([key, value]) => value !== defaults[key]),
  );
}

function mapGroups(
  tuning: Tuning,
  value: (group: keyof Tuning, key: string, value: number) => number,
): Tuning {
  const map = <T extends Constants>(group: keyof Tuning, constants: T) =>
    Object.fromEntries(
      Object.entries(constants).map(([key, old]) => [
        key,
        value(group, key, old),
      ]),
    ) as T;
  return {
    sim: map("sim", tuning.sim),
    presentation: map("presentation", tuning.presentation),
  };
}

interface PanelOptions {
  defaults: Tuning;
  current: Tuning;
  /** Starts over with new constants. Throws if they are refused. */
  apply(tuning: Tuning): void;
}

/** The form that edits every constant. */
export class TuningPanel {
  readonly #root: HTMLElement;
  readonly #status: HTMLElement;
  readonly #fields: HTMLElement;
  readonly #options: PanelOptions;
  #current: Tuning;

  constructor(root: HTMLElement, options: PanelOptions) {
    this.#root = root;
    this.#options = options;
    this.#current = options.current;
    this.#status = byTestId(root, "tuning-status");
    this.#fields = byTestId(root, "tuning-fields");
    this.#render(options.current);

    byTestId(root, "tuning-form").addEventListener("submit", (event) => {
      event.preventDefault();
      this.#apply(
        mapGroups(
          this.#current,
          (group, key) =>
            // An empty field becomes NaN, which is refused like any bad value.
            this.#input(group, key).valueAsNumber,
        ),
      );
    });
    byTestId(root, "tuning-reset").addEventListener("click", () => {
      this.#render(options.defaults);
      this.#apply(options.defaults);
    });
    byTestId(root, "tuning-copy").addEventListener("click", () => {
      this.#copy();
    });
  }

  get isOpen(): boolean {
    return !this.#root.hidden;
  }

  set isOpen(open: boolean) {
    this.#root.hidden = !open;
    this.showStatus("");
  }

  showStatus(text: string, isError = false): void {
    this.#status.textContent = text;
    this.#status.dataset.status = isError ? "error" : "ok";
  }

  #apply(tuning: Tuning): void {
    try {
      this.#options.apply(tuning);
    } catch (error) {
      if (!(error instanceof SimError || error instanceof PresentationError)) {
        throw error;
      }
      this.showStatus(error.name, true);
      return;
    }
    this.#current = tuning;
    saveTuning(tuning, this.#options.defaults);
    this.showStatus("Applied. Restarted from slice 0.");
  }

  async #copy(): Promise<void> {
    try {
      const json = JSON.stringify(this.#current, null, 2);
      await navigator.clipboard.writeText(json);
      this.showStatus("Copied.");
    } catch (error) {
      this.showStatus(`Copy failed: ${error}`, true);
    }
  }

  #render(tuning: Tuning): void {
    const groups = Object.entries(tuning).map(([group, constants]) => {
      const fieldset = document.createElement("fieldset");
      const legend = document.createElement("legend");
      legend.textContent = group;
      fieldset.append(legend);
      for (const [key, value] of Object.entries<number>(constants)) {
        const label = document.createElement("label");
        const input = document.createElement("input");
        input.type = "number";
        input.step = "any";
        input.name = `${group}.${key}`;
        input.value = String(value);
        label.append(key, input);
        fieldset.append(label);
      }
      return fieldset;
    });
    this.#fields.replaceChildren(...groups);
  }

  #input(group: string, key: string): HTMLInputElement {
    const selector = `input[name="${group}.${key}"]`;
    const input = this.#fields.querySelector<HTMLInputElement>(selector);
    if (!input) throw new Error(`no field for ${group}.${key}`);
    return input;
  }
}

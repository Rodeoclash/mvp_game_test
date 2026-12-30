import { byTestId } from "../game/dom";
import {
  type Constants,
  MARK_MODES,
  type Presentation,
  TRAIL_MODES,
} from "../game/settings";
import { SimError } from "../sim";
import { DUMMY_KINDS, type DummyKind, isDummyKind } from "./dummies";

const STORAGE_KEY = "fps_game.sandbox.tuning";

/** The constants of a session. The keys are those of the server's config. */
export interface Tuning {
  sim: Constants;
  presentation: Presentation;
  /** The kind of each player after the user. */
  dummies: string[];
}

type ConstantGroup = "sim" | "presentation";

type Values = Record<string, number | string>;

// Constants that match nothing here end up in a group of their own.
const SIM_SECTIONS: [string, RegExp][] = [
  ["Time and level", /^(action_seconds|tick_rate|arena_scale)$/],
  ["Movement", /^(turn|move|burst|jump|gravity|step|max_slope)/],
  ["Player and view", /^(player|eye|fov|trail)/],
  ["Zone", /^(zone|watch)/],
  ["Aim", /^aim/],
  ["Weapon", /^(fire|bullet)/],
  ["Grenade", /^grenade/],
];

/** A setting of the sandbox that cannot be used. `name` says which. */
export class TuningError extends Error {
  constructor(name: string) {
    super(name);
    this.name = name;
  }
}

/** The simulation checks its own constants. Nothing else checks these. */
export function checkPresentation(presentation: Presentation): void {
  const { trail_mode, mark_mode, ...numbers } = presentation;
  for (const [key, value] of Object.entries(numbers)) {
    if (!Number.isFinite(value) || value <= 0) {
      throw new TuningError(`bad_presentation: ${key}`);
    }
  }
  if (!TRAIL_MODES.includes(trail_mode)) {
    throw new TuningError("bad_presentation: trail_mode");
  }
  if (!MARK_MODES.includes(mark_mode)) {
    throw new TuningError("bad_presentation: mark_mode");
  }
}

/** The dummies to play against. How many fit is up to the simulation. */
export function parseDummies(kinds: readonly string[]): DummyKind[] {
  return kinds.map((kind) => {
    if (!isDummyKind(kind)) throw new TuningError(`bad_dummy: ${kind}`);
    return kind;
  });
}

/** Whether `error` says that a tuning was refused. */
export function isRefusal(error: unknown): error is SimError | TuningError {
  return error instanceof SimError || error instanceof TuningError;
}

/** The defaults with this browser's saved edits applied. */
export function loadTuning(defaults: Tuning): Tuning {
  const saved = localStorage.getItem(STORAGE_KEY);
  if (saved === null) return defaults;
  const edits: Partial<Record<ConstantGroup, Values>> & {
    dummies?: string[];
  } = JSON.parse(saved);
  return {
    ...mapConstants(
      defaults,
      (group, key, value) => edits[group]?.[key] ?? value,
    ),
    dummies: edits.dummies ?? defaults.dummies,
  };
}

// Saves only what differs, so that new server defaults still come through.
function saveTuning(tuning: Tuning, defaults: Tuning): void {
  const sameDummies = tuning.dummies.join() === defaults.dummies.join();
  const edits = {
    sim: changed(tuning.sim, defaults.sim),
    presentation: changed(tuning.presentation, defaults.presentation),
    // Left out of the JSON if undefined.
    dummies: sameDummies ? undefined : tuning.dummies,
  };
  localStorage.setItem(STORAGE_KEY, JSON.stringify(edits));
}

export function clearTuning(): void {
  localStorage.removeItem(STORAGE_KEY);
}

function changed(values: Values, defaults: Values): Values {
  return Object.fromEntries(
    Object.entries(values).filter(([key, value]) => value !== defaults[key]),
  );
}

function mapConstants(
  tuning: Tuning,
  value: (
    group: ConstantGroup,
    key: string,
    value: number | string,
  ) => number | string,
): Pick<Tuning, ConstantGroup> {
  const map = <T extends Values>(group: ConstantGroup, constants: T) =>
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
      this.#apply({
        ...mapConstants(this.#current, (group, key, value) => {
          const input = this.#input(`${group}.${key}`);
          if (typeof value === "string") return input.value.trim();
          // An empty field becomes NaN, which is refused like any bad value.
          return input.valueAsNumber;
        }),
        dummies: this.#input("dummies")
          .value.split(",")
          .map((kind) => kind.trim())
          .filter((kind) => kind !== ""),
      });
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
      if (!isRefusal(error)) throw error;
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

  #render({ sim, presentation, dummies }: Tuning): void {
    const sections = new Map<string, HTMLElement[]>(
      SIM_SECTIONS.map(([title]) => [title, []]),
    );
    for (const [key, value] of Object.entries(sim)) {
      const section = SIM_SECTIONS.find(([, keys]) => keys.test(key));
      const title = section?.[0] ?? "Other";
      const fields = sections.get(title) ?? [];
      fields.push(constantField("sim", key, value));
      sections.set(title, fields);
    }
    const kinds = document.createElement("input");
    kinds.type = "text";
    kinds.name = "dummies";
    kinds.value = dummies.join(", ");
    kinds.title = `Any of: ${DUMMY_KINDS.join(", ")}`;
    this.#fields.replaceChildren(
      ...Array.from(sections, ([title, fields]) => fieldset(title, fields)),
      fieldset(
        "Presentation",
        Object.entries(presentation).map(([key, value]) =>
          constantField("presentation", key, value),
        ),
      ),
      fieldset(`Dummies (${DUMMY_KINDS.join(", ")})`, [kinds]),
    );
  }

  #input(name: string): HTMLInputElement {
    const selector = `input[name="${name}"]`;
    const input = this.#fields.querySelector<HTMLInputElement>(selector);
    if (!input) throw new Error(`no field for ${name}`);
    return input;
  }
}

function fieldset(title: string, fields: HTMLElement[]): HTMLElement {
  const element = document.createElement("fieldset");
  const legend = document.createElement("legend");
  legend.textContent = title;
  element.append(legend, ...fields);
  return element;
}

function constantField(
  group: ConstantGroup,
  key: string,
  value: number | string,
): HTMLElement {
  const label = document.createElement("label");
  const input = document.createElement("input");
  input.type = typeof value === "number" ? "number" : "text";
  if (typeof value === "number") input.step = "any";
  input.name = `${group}.${key}`;
  input.value = String(value);
  label.append(key, input);
  return label;
}

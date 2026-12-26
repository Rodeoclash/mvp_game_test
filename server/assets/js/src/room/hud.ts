import { byTestId, setText } from "../game/dom";
import type { HudPart } from "../game/hud";
import { tintOf } from "../game/tint";
import type { Match, RoomDriver } from "./driver";

/** The clocks, who is ready, and the scoreboard. */
export class RoomHud implements HudPart {
  readonly #root: HTMLElement;
  readonly #driver: RoomDriver;
  readonly #ownName: HTMLElement;
  readonly #countdown: HTMLElement;
  readonly #readyState: HTMLElement;
  readonly #matchClock: HTMLElement;
  readonly #scoreboard: HTMLElement;
  readonly #rows: HTMLElement;
  #drawnRows = "";

  constructor(root: HTMLElement, driver: RoomDriver) {
    this.#root = root;
    this.#driver = driver;
    this.#ownName = byTestId(root, "own-name");
    this.#countdown = byTestId(root, "countdown");
    this.#readyState = byTestId(root, "ready-state");
    this.#matchClock = byTestId(root, "match-clock");
    this.#scoreboard = byTestId(root, "scoreboard");
    this.#rows = byTestId(root, "scoreboard-rows");
  }

  set showsScores(shown: boolean) {
    this.#scoreboard.hidden = !shown;
  }

  update(): void {
    const { match, isReady, hash } = this.#driver;
    if (!match) return;
    const { session, names } = match;
    this.#root.dataset.hash = hash ?? "";
    setText(this.#ownName, names[session.player]);
    this.#ownName.style.setProperty("--tint", tintOf(session.player));
    setText(this.#countdown, this.#countdownText());
    setText(this.#readyState, this.#readyText());
    this.#readyState.dataset.ready = String(isReady);
    setText(this.#matchClock, clock(this.#driver.matchMsLeft));
    if (!this.#scoreboard.hidden) this.#updateRows(match);
  }

  #countdownText(): string {
    const { isPlanning, planningMsLeft } = this.#driver;
    // Rounded up, so that it is only 0 when the time is up.
    return isPlanning ? (Math.ceil(planningMsLeft / 100) / 10).toFixed(1) : "–";
  }

  #readyText(): string {
    const { isLastSlice, isPlanning, isReady, planningMsLeft, waitingFor } =
      this.#driver;
    if (isLastSlice) return "Last slice of the match";
    if (planningMsLeft === 0) return "Time is up";
    if (!isPlanning) return "Planning starts soon";
    const others = `${waitingFor} other ${waitingFor === 1 ? "player" : "players"}`;
    if (isReady) return `Ready, waiting for ${others}`;
    return waitingFor === 0
      ? "Everyone else is ready: press Enter"
      : `Press Enter when ready, ${others} still planning`;
  }

  #updateRows({ session, names }: Match): void {
    const driver = this.#driver;
    const rows = driver.scores
      .map(({ slot, frags }) => ({
        slot,
        name: names[slot],
        frags,
        note: noteOf(driver, slot),
        isUser: slot === session.player,
      }))
      .sort((a, b) => b.frags - a.frags);
    const key = JSON.stringify(rows);
    if (key === this.#drawnRows) return;
    this.#drawnRows = key;
    this.#rows.replaceChildren(
      ...rows.map(({ slot, name, frags, note, isUser }) => {
        const row = document.createElement("tr");
        row.dataset.testid = "scoreboard-row";
        row.dataset.player = String(slot);
        row.toggleAttribute("data-you", isUser);
        row.style.setProperty("--tint", tintOf(slot));
        for (const text of [name, String(frags), note]) {
          const cell = document.createElement("td");
          cell.textContent = text;
          row.append(cell);
        }
        return row;
      }),
    );
  }
}

/** What the player in `slot` is up to, or an empty string. */
export function noteOf(driver: RoomDriver, slot: number): string {
  if (!driver.isPlayerConnected(slot)) return "disconnected";
  return driver.isPlayerReady(slot) ? "✓ ready" : "";
}

/** Minutes and seconds. */
function clock(ms: number): string {
  const seconds = Math.ceil(ms / 1000);
  const rest = String(seconds % 60).padStart(2, "0");
  return `${Math.floor(seconds / 60)}:${rest}`;
}

import { byTestId, setText } from "../game/dom";
import { tintOf } from "../game/tint";
import type { Lobby, Result } from "./channel";

const NOTICE_MS = 2000;

export interface LobbyOptions {
  /** The address of the room. */
  link: string;
  onReady(): void;
  onLeave(): void;
}

/** Who is in the room, and the button that starts the match. */
export class LobbyView {
  readonly #players: HTMLElement;
  readonly #need: HTMLElement;
  readonly #ready: HTMLElement;
  readonly #lastResult: HTMLElement;
  readonly #link: HTMLInputElement;
  readonly #copy: HTMLElement;
  #copyTimer = 0;

  constructor(root: HTMLElement, { link, onReady, onLeave }: LobbyOptions) {
    this.#players = byTestId(root, "lobby-players");
    this.#need = byTestId(root, "lobby-need");
    this.#ready = byTestId(root, "lobby-ready");
    this.#lastResult = byTestId(root, "lobby-last-result");
    this.#link = byTestId<HTMLInputElement>(root, "lobby-link");
    this.#copy = byTestId(root, "lobby-copy");
    this.#link.value = link;
    this.#link.addEventListener("focus", () => this.#link.select());
    this.#copy.addEventListener("click", () => this.#copyLink());
    this.#ready.addEventListener("click", onReady);
    byTestId(root, "lobby-leave").addEventListener("click", onLeave);
  }

  update(lobby: Lobby): void {
    const { players, last_result } = lobby;
    this.#players.replaceChildren(
      ...players.map(({ name, ready, you }, slot) => {
        const item = document.createElement("li");
        item.dataset.testid = "lobby-player";
        item.dataset.ready = String(ready);
        item.toggleAttribute("data-you", you);
        item.style.setProperty("--tint", tintOf(slot));
        const label = document.createElement("span");
        label.textContent = you ? `${name} (you)` : name;
        const mark = document.createElement("strong");
        mark.textContent = ready ? "✓ Ready" : "Not ready";
        item.append(label, mark);
        return item;
      }),
    );
    setText(this.#need, needText(lobby));
    const isReady = players.some(({ you, ready }) => you && ready);
    setText(this.#ready, isReady ? "Cancel ready" : "Ready");
    this.#ready.dataset.ready = String(isReady);
    this.#lastResult.hidden = last_result === null;
    if (last_result) showResult(this.#lastResult, last_result);
  }

  async #copyLink(): Promise<void> {
    const copied = await copyText(this.#link);
    setText(this.#copy, copied ? "Copied" : "Press Ctrl+C or ⌘C to copy");
    window.clearTimeout(this.#copyTimer);
    this.#copyTimer = window.setTimeout(() => {
      setText(this.#copy, "Copy link");
    }, NOTICE_MS);
  }
}

/** Fills the elements for the outcome of a match in `root`. */
export function showResult(root: HTMLElement, result: Result): void {
  const { scores, winners } = result;
  const names = scores
    .filter(({ slot }) => winners.includes(slot))
    .map(({ name }) => name);
  setText(
    byTestId(root, "result-winners"),
    names.length === 1
      ? `${names[0]} wins`
      : `${names.join(" and ")} share the win`,
  );
  byTestId(root, "result-scores").replaceChildren(
    ...scores
      .toSorted((a, b) => b.frags - a.frags)
      .map(({ slot, name, frags }) => {
        const row = document.createElement("li");
        row.dataset.testid = "result-score";
        row.toggleAttribute("data-winner", winners.includes(slot));
        row.style.setProperty("--tint", tintOf(slot));
        const label = document.createElement("span");
        label.textContent = name;
        const count = document.createElement("strong");
        count.textContent = `${frags} ${frags === 1 ? "frag" : "frags"}`;
        row.append(label, count);
        return row;
      }),
  );
}

/** What the match is waiting for. */
function needText({ players, min_players, max_players }: Lobby): string {
  const missing = min_players - players.length;
  if (missing > 0) {
    return `Need at least ${min_players} players: waiting for ${missing} more.`;
  }
  const unready = players.filter(({ ready }) => !ready).length;
  const room = `${players.length} of at most ${max_players} players are here.`;
  return `${room} The match starts when all are ready: waiting for ${unready}.`;
}

/** Copies the text of `input`. Leaves it selected if that is not possible. */
async function copyText(input: HTMLInputElement): Promise<boolean> {
  input.select();
  try {
    // Missing on a page served over plain http, such as on a local network.
    if (navigator.clipboard) {
      await navigator.clipboard.writeText(input.value);
      return true;
    }
  } catch {
    // Not allowed. The old way can still work.
  }
  return document.execCommand("copy");
}

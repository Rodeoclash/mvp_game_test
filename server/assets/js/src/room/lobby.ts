import { byTestId, setText } from "../game/dom";
import { tintOf } from "../game/tint";
import { BOT_STYLES, type BotStyle } from "../sim";
import type { Lobby, LobbyPlayer, Result } from "./channel";

const NOTICE_MS = 2000;

/** Why the lobby did not change, by the reason that the server gives. */
const REFUSALS: Record<string, string> = {
  in_progress:
    "The match has started. Bots and the level only change in the lobby.",
  full: "This room is full. Remove a bot to make room for another.",
  bad_style: "The server does not know this style of bot.",
  not_a_bot: "That bot is no longer here.",
  bad_map: "The server does not have this level.",
};

/** What to call a level, by its name on the server. */
const MAP_LABELS: Record<string, string> = {
  office02: "Office HQ, three floors",
  office01: "Office",
  campus01: "Campus, two floors",
};

export function mapLabel(name: string): string {
  return MAP_LABELS[name] ?? name;
}

export function lobbyRefusalText(reason: string): string {
  return REFUSALS[reason] ?? `The server refused: ${reason}`;
}

export interface LobbyOptions {
  /** The address of the room. */
  link: string;
  onReady(): void;
  onAddBot(style: BotStyle): void;
  /** `index` is the position among the players. */
  onRemoveBot(index: number): void;
  onSetMap(map: string): void;
  onLeave(): void;
}

/** Who is in the room, and the button that starts the match. */
export class LobbyView {
  readonly #players: HTMLElement;
  readonly #map: HTMLSelectElement;
  readonly #need: HTMLElement;
  readonly #ready: HTMLElement;
  readonly #lastResult: HTMLElement;
  readonly #link: HTMLInputElement;
  readonly #copy: HTMLElement;
  readonly #onRemoveBot: LobbyOptions["onRemoveBot"];
  #maps = "";
  #copyTimer = 0;

  constructor(root: HTMLElement, options: LobbyOptions) {
    const { link, onReady, onAddBot, onRemoveBot, onSetMap, onLeave } = options;
    this.#onRemoveBot = onRemoveBot;
    this.#players = byTestId(root, "lobby-players");
    this.#map = byTestId<HTMLSelectElement>(root, "lobby-map");
    this.#map.addEventListener("change", () => onSetMap(this.#map.value));
    this.#need = byTestId(root, "lobby-need");
    this.#ready = byTestId(root, "lobby-ready");
    this.#lastResult = byTestId(root, "lobby-last-result");
    this.#link = byTestId<HTMLInputElement>(root, "lobby-link");
    this.#copy = byTestId(root, "lobby-copy");
    this.#link.value = link;
    this.#link.addEventListener("focus", () => this.#link.select());
    this.#copy.addEventListener("click", () => this.#copyLink());
    this.#ready.addEventListener("click", onReady);
    const style = byTestId<HTMLSelectElement>(root, "lobby-bot-style");
    style.replaceChildren(
      ...BOT_STYLES.map((name) => new Option(capitalize(name), name)),
    );
    byTestId(root, "lobby-add-bot").addEventListener("click", () => {
      onAddBot(style.value as BotStyle);
    });
    byTestId(root, "lobby-leave").addEventListener("click", onLeave);
  }

  update(lobby: Lobby): void {
    const { players, last_result, map, maps } = lobby;
    this.#players.replaceChildren(
      ...players.map((player, index) => this.#row(player, index)),
    );
    // Replacing the options would close the list while the user has it open.
    if (maps.join() !== this.#maps) {
      this.#maps = maps.join();
      this.#map.replaceChildren(
        ...maps.map((name) => new Option(mapLabel(name), name)),
      );
    }
    // Also undoes a choice that the server refused.
    this.#map.value = map;
    setText(this.#need, needText(lobby));
    const isReady = players.some(({ you, ready }) => you && ready);
    setText(this.#ready, isReady ? "Cancel ready" : "Ready");
    this.#ready.dataset.ready = String(isReady);
    this.#lastResult.hidden = last_result === null;
    if (last_result) showResult(this.#lastResult, last_result);
  }

  #row({ name, bot, ready, you }: LobbyPlayer, index: number): HTMLElement {
    const item = document.createElement("li");
    item.dataset.testid = "lobby-player";
    item.dataset.ready = String(ready);
    item.toggleAttribute("data-you", you);
    item.style.setProperty("--tint", tintOf(index));
    const label = document.createElement("span");
    label.textContent = you ? `${name} (you)` : name;
    const mark = document.createElement("strong");
    mark.textContent = ready ? "✓ Ready" : "Not ready";
    item.append(label, mark);
    if (bot !== null) {
      item.dataset.bot = bot;
      const tag = document.createElement("small");
      tag.className = "room-bot";
      tag.textContent = "Bot";
      label.append(" ", tag);
      const remove = document.createElement("button");
      remove.type = "button";
      remove.dataset.testid = "lobby-remove-bot";
      remove.textContent = "Remove";
      remove.setAttribute("aria-label", `Remove ${name}`);
      remove.addEventListener("click", () => this.#onRemoveBot(index));
      item.append(remove);
    }
    return item;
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

function capitalize(text: string): string {
  return text[0].toUpperCase() + text.slice(1);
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

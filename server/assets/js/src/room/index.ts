import { byTestId, setText } from "../game/dom";
import { Hud, PlayerRows } from "../game/hud";
import { Keyboard, listen } from "../game/input";
import { parseLevel } from "../game/level";
import type { Session } from "../game/session";
import { type Presentation, viewOptions } from "../game/settings";
import { View } from "../game/view";
import { fetchBytes, fetchOk } from "../http";
import { loadSim } from "../sim";
import { RoomConnection } from "./channel";
import { feedLines, RoomDriver } from "./driver";
import { noteOf, RoomHud } from "./hud";
import { LobbyView, lobbyRefusalText, showResult } from "./lobby";
import { RoomStorage } from "./storage";

interface RoomResponse {
  wasm_path: string;
  presentation: Presentation;
}

/** The sections of the page. One is on screen at a time. */
const SECTIONS = [
  "room-name-form",
  "room-lobby",
  "room-game",
  "room-result",
  "room-refused",
] as const;

type Section = (typeof SECTIONS)[number];

// How often the match goes on without frames. A browser draws none in a hidden
// tab or a covered window, and slows timers down to about one per second.
const BACKGROUND_INTERVAL_MS = 100;

const NOTICE_MS = 4000;

const BAD_NAME = "That name does not work. Use 1 to 20 letters or digits.";
const OTHER_TAB =
  "This room is open in another tab, which took over from here.";

/** Why the user is not in the room, by the reason that the server gives. */
const REFUSALS: Record<string, string> = {
  not_found: "This room is closed. Rooms close when everyone has left.",
  in_progress: "Game in progress. You can join once this match is over.",
  full: "This room is full.",
};

/** Runs a room in the page the server rendered in `root`. */
export async function runRoom(root: HTMLElement): Promise<void> {
  try {
    await start(root);
  } catch (error) {
    setText(
      byTestId(root, "room-message"),
      `The room failed to start: ${error}`,
    );
  }
}

async function start(root: HTMLElement): Promise<void> {
  const { room: roomId, bootstrapUrl } = root.dataset;
  if (!roomId || !bootstrapUrl) throw new Error("the page names no room");
  const response = await fetchOk(bootstrapUrl);
  const { wasm_path, presentation }: RoomResponse = await response.json();
  const sim = await loadSim(wasm_path);
  const storage = new RoomStorage(roomId);
  const page = new Page(root);

  const connection = new RoomConnection(roomId, {
    onJoined: (token) => {
      storage.token = token;
      storage.claim();
      page.say("");
    },
    onRefused: (reason) => {
      driver.close();
      if (reason === "bad_name") {
        page.say(BAD_NAME);
        page.show("room-name-form");
        return;
      }
      if (reason === "not_found") storage.forget();
      page.refuse(REFUSALS[reason] ?? `The server refused: ${reason}`);
    },
    onLost: () => {
      page.say("Connection lost. Reconnecting…");
      driver.connectionLost();
    },
  });
  storage.onClaimed(() => {
    connection.close();
    driver.close();
    page.refuse(OTHER_TAB);
  });

  const driver = new RoomDriver({
    sim,
    loadMap: fetchBytes,
    presentation,
    channel: connection,
    now: () => performance.now(),
    onLobbyRefused: (reason) => {
      page.notify(lobbyRefusalText(reason));
      if (driver.lobby) lobbyView.update(driver.lobby);
    },
    onLoadFailed: (error) => {
      connection.close();
      driver.close();
      page.refuse(`The level failed to load: ${error}`);
    },
    onChange: () => {
      const { match, result, lobby } = driver;
      if (match) {
        page.show("room-game");
      } else if (result) {
        showResult(byTestId(root, "room-result"), result);
        page.show("room-result");
      } else if (lobby) {
        lobbyView.update(lobby);
        page.show("room-lobby");
      }
    },
  });
  const lobbyView = new LobbyView(byTestId(root, "room-lobby"), {
    link: location.href,
    onReady: () => driver.toggleReady(),
    onAddBot: (style) => driver.addBot(style),
    onRemoveBot: (index) => driver.removeBot(index),
    onSetMap: (map) => driver.setMap(map),
    onLeave: () => {
      connection.push("leave", {});
      storage.forget();
      location.assign("/");
    },
  });
  byTestId(root, "result-continue").addEventListener("click", () => {
    driver.dismissResult();
  });

  runMatches(byTestId(root, "room-game"), driver, presentation);

  const join = (name: string) => {
    page.say("Joining…");
    connection.join(name, () => storage.token);
  };
  const form = byTestId<HTMLFormElement>(root, "room-name-form");
  const nameInput = byTestId<HTMLInputElement>(root, "room-name");
  nameInput.value = storage.name ?? "";
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    storage.name = nameInput.value;
    form.hidden = true;
    join(nameInput.value);
  });

  // Back in the room after a reload.
  if (storage.token !== null && storage.name !== null) {
    join(storage.name);
  } else {
    page.say("");
    page.show("room-name-form");
    nameInput.focus();
  }
}

/** Plays every match of `driver` in `root`. */
function runMatches(
  root: HTMLElement,
  driver: RoomDriver,
  presentation: Presentation,
): void {
  const canvas = byTestId<HTMLCanvasElement>(root, "view");
  const view = new View(canvas);
  const roomHud = new RoomHud(root, driver);
  const hud = new Hud(root, {
    feedLines: (events) => {
      const { match } = driver;
      return match ? feedLines(events, match.names, match.session.player) : [];
    },
    names: () => driver.match?.names ?? [],
    parts: [
      roomHud,
      new PlayerRows(byTestId(root, "players"), {
        testId: "player",
        names: () => driver.match?.names ?? [],
        note: (slot) => noteOf(driver, slot),
      }),
    ],
  });
  const keyboard = new Keyboard();
  listen(canvas, keyboard, {
    session: () => driver.match?.session ?? null,
    isPaused: () => !driver.match,
    mouseSensitivity: () => presentation.mouse_sensitivity_cdeg_per_px,
    onEnter: () => driver.toggleReady(),
    onHelp: () => hud.toggleHelp(),
    onRefusal: (refusal) => hud.refuse(refusal),
  });
  listenForScores(driver, roomHud);

  let updatedHash: string | null = null;
  const update = () => {
    if (driver.hash !== updatedHash) {
      // A key held down since the last slice must not spend time from the new
      // one.
      keyboard.clear();
      updatedHash = driver.hash;
    }
    driver.update(() => keyboard.poll());
    // A tap during playback is not meant for the plan that follows.
    if (driver.match?.session.phase !== "planning") keyboard.clearTaps();
  };
  window.setInterval(update, BACKGROUND_INTERVAL_MS);

  let drawn: Session | null = null;
  const onFrame = () => {
    requestAnimationFrame(onFrame);
    update();
    const { match } = driver;
    if (!match) {
      if (drawn) document.exitPointerLock();
      drawn = null;
      return;
    }
    const { session, constants, names, map } = match;
    if (session !== drawn) {
      view.load(
        parseLevel(map),
        viewOptions(constants, presentation, session, names),
      );
      drawn = session;
    }
    view.draw(session);
    hud.update(session, constants);
  };
  requestAnimationFrame(onFrame);
}

/** Shows the scoreboard for as long as Tab is held down in a match. */
function listenForScores(driver: RoomDriver, hud: RoomHud): void {
  window.addEventListener("keydown", (event) => {
    if (event.code !== "Tab" || !driver.match) return;
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    event.preventDefault();
    hud.showsScores = true;
  });
  window.addEventListener("keyup", (event) => {
    if (event.code === "Tab") hud.showsScores = false;
  });
  window.addEventListener("blur", () => {
    hud.showsScores = false;
  });
}

/** The parts of the page around the game. */
class Page {
  readonly #root: HTMLElement;
  readonly #message: HTMLElement;
  #noticeTimer = 0;

  constructor(root: HTMLElement) {
    this.#root = root;
    this.#message = byTestId(root, "room-message");
  }

  /** Shows a line above everything else, or none if `text` is empty. */
  say(text: string): void {
    window.clearTimeout(this.#noticeTimer);
    setText(this.#message, text);
    this.#message.hidden = text === "";
  }

  /** Shows a line for a moment. */
  notify(text: string): void {
    this.say(text);
    this.#noticeTimer = window.setTimeout(() => this.say(""), NOTICE_MS);
  }

  show(shown: Section): void {
    if (!byTestId(this.#root, shown).hidden) return;
    for (const section of SECTIONS) {
      byTestId(this.#root, section).hidden = section !== shown;
    }
    // Otherwise Space and Enter would still press the button that led here.
    if (document.activeElement instanceof HTMLElement) {
      document.activeElement.blur();
    }
  }

  /** Says why the user cannot be in the room, and offers another one. */
  refuse(text: string): void {
    this.say(text);
    this.show("room-refused");
  }
}

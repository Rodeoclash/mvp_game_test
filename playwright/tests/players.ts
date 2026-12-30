import { type ChildProcess, spawn } from "node:child_process";
import {
  type Browser,
  type BrowserContext,
  test as base,
  expect,
  type Page,
} from "@playwright/test";
import { expectPhase, PHASE_TIMEOUT_MS, watchProblems } from "./helpers";

// Smaller than usual, as several are drawn at once, and in software.
const VIEWPORT = { width: 960, height: 540 };

export interface PlayerOptions {
  /** Whether planning and the match end within seconds by themselves. */
  isQuick: boolean;
  /** The level that rooms play, or `null` for the one that they start with. */
  level: string | null;
}

interface Fixtures {
  /** Opens `path` as someone new, on a computer of their own. */
  newPage(path: string): Promise<Page>;
  /** Players with these names in the lobby of a new room. */
  lobbyOf(...names: string[]): Promise<Page[]>;
  /** Players with these names who are planning the first slice of a match. */
  matchOf(...names: string[]): Promise<Page[]>;
}

export const test = base.extend<Fixtures & PlayerOptions>({
  isQuick: [false, { option: true }],
  level: [null, { option: true }],

  baseURL: async ({ baseURL, isQuick }, use) => {
    const quick = process.env.QUICK_BASE_URL ?? "http://localhost:4001";
    await use(isQuick ? quick : baseURL);
  },

  newPage: async ({ playwright, browser, browserName, baseURL }, use) => {
    const contexts: BrowserContext[] = [];
    const browsers: Browser[] = [];
    const screens: ChildProcess[] = [];
    const problems: string[] = [];

    await use(async (path) => {
      let own = browser;
      if (browserName === "firefox") {
        // It has a window for each page, and draws nothing in one that is
        // covered. So each player gets a screen.
        const [screen, display] = await startScreen();
        screens.push(screen);
        own = await playwright.firefox.launch({
          headless: false,
          env: { ...process.env, DISPLAY: display },
        });
        browsers.push(own);
      }
      const context = await own.newContext({ baseURL, viewport: VIEWPORT });
      contexts.push(context);
      const page = await context.newPage();
      watchProblems(page, problems);
      await page.goto(path);
      return page;
    });

    for (const context of contexts) await context.close();
    for (const own of browsers) await own.close();
    for (const screen of screens) screen.kill();
    expect(problems).toEqual([]);
  },

  lobbyOf: async ({ newPage, level }, use) => {
    await use(async (...names) => {
      const first = await newPage("/");
      await first.getByTestId("create-room").click();
      await join(first, names[0]);
      if (level) await chooseLevel(first, level);
      const link = await first.getByTestId("lobby-link").inputValue();
      const others = await Promise.all(names.slice(1).map(() => newPage(link)));
      // One after another, as the order decides where everyone starts.
      for (const [i, page] of others.entries()) await join(page, names[i + 1]);
      const pages = [first, ...others];
      for (const page of pages) {
        await expect(page.getByTestId("lobby-player")).toHaveCount(
          names.length,
        );
      }
      return pages;
    });
  },

  matchOf: async ({ lobbyOf }, use) => {
    await use(async (...names) => {
      const pages = await lobbyOf(...names);
      await startMatch(pages);
      return pages;
    });
  },
});

/** Starts an X server, and returns it with the name of its display. */
async function startScreen(): Promise<[ChildProcess, string]> {
  const screen = spawn(
    "Xvfb",
    ["-displayfd", "3", "-screen", "0", "1280x1024x24", "-nolisten", "tcp"],
    { stdio: ["ignore", "ignore", "ignore", "pipe"] },
  );
  const number = await new Promise<string>((resolve, reject) => {
    screen.once("error", reject);
    screen.once("exit", () => reject(new Error("Xvfb did not start")));
    screen.stdio[3]?.once("data", (data) => resolve(String(data).trim()));
  });
  return [screen, `:${number}`];
}

async function join(page: Page, name: string): Promise<void> {
  await page.getByTestId("room-name").fill(name);
  await page.getByTestId("room-join").click();
  await expect(page.getByTestId("room-lobby")).toBeVisible();
}

/** Chooses the level called `name` in the lobby. */
export async function chooseLevel(page: Page, name: string): Promise<void> {
  const levels = page.getByTestId("lobby-map");
  await levels.selectOption(name);
  await expect(levels).toHaveValue(name);
}

/** Adds a bot in the lobby, and waits until it is there. */
export async function addBot(page: Page, style: string): Promise<void> {
  const bots = page.locator(
    `[data-testid="lobby-player"][data-bot="${style}"]`,
  );
  const count = await bots.count();
  await page.getByTestId("lobby-bot-style").selectOption(style);
  await page.getByTestId("lobby-add-bot").click();
  await expect(bots).toHaveCount(count + 1);
}

/** Starts a match from the lobby. */
export async function startMatch(pages: Page[]): Promise<void> {
  for (const page of pages) await page.getByTestId("lobby-ready").click();
  await expectPlanning(pages, 0);
}

/** Waits until all of `pages` plan the slice at `index`, from the same state. */
export async function expectPlanning(
  pages: Page[],
  index: number,
): Promise<void> {
  for (const page of pages) {
    await expect(page.getByTestId("slice-index")).toHaveText(String(index), {
      timeout: PHASE_TIMEOUT_MS,
    });
    await expectPhase(page, "PLANNING");
  }
  const hashes = await Promise.all(pages.map(hashOf));
  expect(new Set(hashes).size).toBe(1);
  if (index > 0) expect(hashes[0]).toMatch(/^[0-9a-f]{16}$/);
}

/** The hash of the state that the slice being planned starts from. */
export async function hashOf(page: Page): Promise<string | null> {
  return page.getByTestId("room-game").getAttribute("data-hash");
}

export async function pressReady(page: Page): Promise<void> {
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("ready-state")).toHaveAttribute(
    "data-ready",
    "true",
  );
}

/** Ends the planning of the slice at `index`, and watches it. */
export async function playSlice(pages: Page[], index: number): Promise<void> {
  // The last one ends the phase for everyone, which clears the mark.
  for (const page of pages.slice(0, -1)) await pressReady(page);
  await pages[pages.length - 1].keyboard.press("Enter");
  await expectPlanning(pages, index + 1);
}

/**
 * Keeps `page` from drawing, as in a window that is covered. Returns a function
 * that ends it.
 */
export async function cover(page: Page): Promise<() => Promise<void>> {
  // A real window on top only stops Firefox, and not at every size. The others
  // have no window here.
  await page.evaluate(() => {
    const draw = window.requestAnimationFrame;
    const waiting: FrameRequestCallback[] = [];
    window.requestAnimationFrame = (callback) => waiting.push(callback);
    window.addEventListener(
      "test:uncover",
      () => {
        window.requestAnimationFrame = draw;
        for (const callback of waiting) draw.call(window, callback);
      },
      { once: true },
    );
  });
  return () =>
    page.evaluate(() => {
      window.dispatchEvent(new Event("test:uncover"));
    });
}

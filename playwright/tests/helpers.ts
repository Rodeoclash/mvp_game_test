import { expect, type Page, test } from "@playwright/test";

// Software rendering is slow, and time in the sandbox slows down with it.
export const PHASE_TIMEOUT_MS = 30_000;

/** Ticks in a second and in a slice with the game's constants. */
export const TICK_RATE = 60;
export const SLICE_TICKS = 90;

/** Ticks from a throw to its blast, which is what an arc shows. */
export const FUSE_TICKS = 135;

// Firefox reports it as an error when a page with a WebSocket is left.
const LEFT_THE_PAGE = /was interrupted while the page was loading/;

/** Adds everything that goes wrong in `page` from now on to `problems`. */
export function watchProblems(page: Page, problems: string[] = []): string[] {
  page.on("console", (message) => {
    if (message.type() !== "error") return;
    if (!LEFT_THE_PAGE.test(message.text())) problems.push(message.text());
  });
  page.on("pageerror", (error) => problems.push(error.message));
  return problems;
}

/** Saves what `page` shows, for people to look at. */
export async function shoot(page: Page, name: string): Promise<void> {
  const { project } = test.info();
  await page.screenshot({
    path: `test-results/${name}-${project.name}.png`,
  });
}

export async function expectPhase(page: Page, phase: string): Promise<void> {
  await expect(page.getByTestId("phase")).toHaveText(phase, {
    timeout: PHASE_TIMEOUT_MS,
  });
}

/**
 * Waits for a frame in which every element, by its selector, shows its text. Looks
 * at each frame, where `expect` can miss what is there for a moment only. Has to
 * begin before whatever leads there.
 */
export async function seeFrame(
  page: Page,
  shown: Record<string, string>,
): Promise<void> {
  await page.waitForFunction(
    (parts) =>
      parts.every(([selector, text]) =>
        document.querySelector(selector)?.textContent?.includes(text),
      ),
    Object.entries(shown),
    { timeout: PHASE_TIMEOUT_MS },
  );
}

export const PHASE = '[data-testid="phase"]';

/**
 * Makes the page believe that the canvas, which the mouse is moved to, has the
 * pointer lock. The real mouse must not move after this, or the view turns.
 */
async function fakeLock(page: Page): Promise<void> {
  if (await page.evaluate(() => document.pointerLockElement !== null)) return;
  await page.mouse.move(640, 360);
  // The event for that can come late, and would count as a turn.
  await waitForFrames(page, 2);
  await page.evaluate(() => {
    const canvas = document.querySelector("canvas");
    Object.defineProperty(document, "pointerLockElement", {
      configurable: true,
      get: () => canvas,
    });
    document.dispatchEvent(new Event("pointerlockchange"));
  });
}

/** Moves the mouse as if the canvas had the pointer lock. */
async function moveMouse(page: Page, movementX: number, movementY = 0) {
  await fakeLock(page);
  await page.evaluate(
    ([x, y]) => {
      const event = new MouseEvent("mousemove", { bubbles: true });
      Object.defineProperties(event, {
        movementX: { value: x },
        movementY: { value: y },
      });
      document.dispatchEvent(event);
    },
    [movementX, movementY],
  );
}

export async function ticksUsed(page: Page): Promise<number> {
  return Number(await page.getByTestId("ticks-used").textContent());
}

export async function position(page: Page): Promise<number[]> {
  const text = await page.getByTestId("ghost-position").textContent();
  return (text ?? "").split(" ").map(Number);
}

/** How far the user of `page` is from `place`, in metres. */
export async function distanceTo(page: Page, place: number[]): Promise<number> {
  return between(await position(page), place);
}

/** Holds `key` until the plan has at least `ticks` ticks. */
export async function holdUntil(page: Page, key: string, ticks: number) {
  await page.keyboard.down(key);
  await expect
    .poll(() => ticksUsed(page), { timeout: PHASE_TIMEOUT_MS })
    .toBeGreaterThanOrEqual(ticks);
  await page.keyboard.up(key);
}

/**
 * Taps a key, by its `code`, once for each of exactly `ticks` ticks. A key that
 * is held, as in `holdUntil`, can count for a few more.
 */
export async function tapFor(
  page: Page,
  code: string,
  ticks: number,
): Promise<void> {
  await page.evaluate(
    async ([code, ticks]) => {
      const readout = document.querySelector('[data-testid="ticks-used"]');
      const used = () => Number(readout?.textContent);
      const end = used() + ticks;
      while (used() < end) {
        const before = used();
        // Both before the next tick, which would see the key held otherwise.
        window.dispatchEvent(new KeyboardEvent("keydown", { code }));
        window.dispatchEvent(new KeyboardEvent("keyup", { code }));
        while (used() === before) {
          await new Promise((resolve) => requestAnimationFrame(resolve));
        }
      }
    },
    [code, ticks] as const,
  );
}

/**
 * Turns the wheel until the text of the element `readout` matches: up is away from
 * the user, for a larger zone.
 */
export async function wheelTo(
  page: Page,
  readout: string,
  text: RegExp,
  direction: "up" | "down",
): Promise<void> {
  const element = page.getByTestId(readout);
  await expect(async () => {
    const shown = (await element.textContent()) ?? "";
    if (!text.test(shown)) {
      await page.mouse.wheel(0, direction === "up" ? -100 : 100);
      await waitForFrames(page, 2);
    }
    await expect(element).toHaveText(text, { timeout: 1 });
  }).toPass({ intervals: [50], timeout: PHASE_TIMEOUT_MS });
}

/** Where the camera looks: degrees to the left of north, and up. */
export async function viewOf(page: Page): Promise<[number, number]> {
  const text = await page.getByTestId("view").getAttribute("data-view");
  const [yaw, pitch] = (text ?? "").split(" ").map(Number);
  return [yaw, pitch];
}

/** Degrees between two views, the short way round. */
export function viewsApart(a: number[], b: number[]): number {
  const yaw = ((((a[0] - b[0]) % 360) + 540) % 360) - 180;
  return Math.hypot(yaw, a[1] - b[1]);
}

/**
 * Turns the view, in degrees, and waits until it is there. On the spot, that takes
 * a tick for each full turn cap.
 */
export async function look(
  page: Page,
  right: number,
  down: number,
): Promise<void> {
  const response = await page.request.get("/api/room");
  const { presentation } = await response.json();
  const pixelsPerDegree = 100 / presentation.mouse_sensitivity_cdeg_per_px;
  await fakeLock(page);
  await waitForFrames(page, 2);
  const [yaw, pitch] = await viewOf(page);
  const target = [yaw - right, pitch - down];
  await moveMouse(page, right * pixelsPerDegree, down * pixelsPerDegree);
  await expect
    .poll(async () => viewsApart(await viewOf(page), target), {
      intervals: [50],
      timeout: PHASE_TIMEOUT_MS,
    })
    .toBeLessThan(0.05);
}

async function click(page: Page, button: "left" | "right"): Promise<void> {
  await fakeLock(page);
  await page.mouse.down({ button });
  await page.mouse.up({ button });
}

/** Presses the right button in the view, which takes something back. */
export async function rightClick(page: Page): Promise<void> {
  await click(page, "right");
}

/** Puts a zone up under the crosshair. */
export async function placeZone(page: Page): Promise<void> {
  await click(page, "left");
  await expect(page.getByTestId("zone-status")).toHaveText("placed");
}

/** Takes back the zone of the plan, or drops the one from the last slice. */
export async function takeBackZone(page: Page): Promise<void> {
  await rightClick(page);
  await expect(page.getByTestId("zone-status")).toHaveText("not placed");
}

/** Arms a throw along the view, after turning it up by `degrees`. */
export async function armThrow(page: Page, degrees: number): Promise<void> {
  await look(page, 0, -degrees);
  await page.keyboard.press("g");
  await expect(page.getByTestId("grenade-status")).toHaveText("armed");
}

/** Makes the throw that is armed at this point of the plan. */
export async function makeThrow(page: Page): Promise<void> {
  await click(page, "left");
  await expect(page.getByTestId("grenade-status")).toHaveText("set");
}

interface Arc {
  start: number[];
  end: number[];
  points: number;
}

/** The arc of a throw as it is drawn right now. Has no points if there is none. */
export async function drawnArc(page: Page): Promise<Arc> {
  await waitForFrames(page, 3);
  return page.getByTestId("view").evaluate((canvas: HTMLElement) => {
    const { arcStart = "", arcEnd = "", arcPoints } = canvas.dataset;
    const point = (text: string) =>
      text === "" ? [] : text.split(" ").map(Number);
    return {
      start: point(arcStart),
      end: point(arcEnd),
      points: Number(arcPoints),
    };
  });
}

/** How full the meter around the zone is, from 0 to 1, or `null` without one. */
export async function armMeter(page: Page): Promise<number | null> {
  await waitForFrames(page, 3);
  const text = await page.getByTestId("view").getAttribute("data-arm-meter");
  return text ? Number(text) : null;
}

interface Trail {
  player: number;
  start: number[];
  end: number[];
  died: boolean;
  firstTick: number;
}

/** The stretches in which the others were seen to go, as they are drawn right now. */
export async function drawnTrails(page: Page): Promise<Trail[]> {
  await waitForFrames(page, 3);
  const text = await page.getByTestId("view").getAttribute("data-trails");
  if (!text) return [];
  return text.split(", ").map((trail) => {
    const [player, ...places] = trail.split(" ").map(Number);
    return {
      player,
      start: places.slice(0, 3),
      end: places.slice(3, 6),
      died: places[6] === 1,
      firstTick: places[7],
    };
  });
}

/** Lets `change` edit the JSON that `page` gets from `url`. */
export async function editJson<T>(
  page: Page,
  url: string | RegExp,
  change: (json: T) => void,
): Promise<void> {
  await page.route(url, async (route) => {
    // Firefox accepts zstd, which Playwright cannot decode.
    const headers = { ...route.request().headers(), "accept-encoding": "gzip" };
    const response = await route.fetch({ headers });
    const json: T = await response.json();
    change(json);
    await route.fulfill({ response, json });
  });
}

/** Metres between two places. */
export function between(a: number[], b: number[]): number {
  return Math.hypot(...a.map((value, axis) => value - b[axis]));
}

/** Every part of the HUD that has a place of its own on the screen. */
const PANELS = [
  "hud-info",
  "hud-status",
  "hud-combat",
  "hud-health",
  "hud-budget",
  "hud-loadout",
  "help",
];

/** Checks that no part of the HUD covers another or leaves the screen. */
export async function expectNoOverlaps(page: Page): Promise<void> {
  const { width, height } = page.viewportSize() ?? { width: 0, height: 0 };
  const boxes = [];
  for (const id of PANELS) {
    const panel = page.getByTestId(id);
    // The keys are hidden most of the time.
    if (!(await panel.isVisible())) continue;
    const box = await panel.boundingBox();
    if (box) boxes.push({ id, ...box });
  }
  expect(boxes.length).toBeGreaterThanOrEqual(PANELS.length - 1);
  const problems: string[] = [];
  for (const [i, a] of boxes.entries()) {
    const isInside =
      a.x >= 0 &&
      a.y >= 0 &&
      a.x + a.width <= width &&
      a.y + a.height <= height;
    if (!isInside) problems.push(`${a.id} leaves the screen`);
    for (const b of boxes.slice(i + 1)) {
      const isApart =
        a.x + a.width <= b.x ||
        b.x + b.width <= a.x ||
        a.y + a.height <= b.y ||
        b.y + b.height <= a.y;
      if (!isApart) problems.push(`${a.id} covers ${b.id}`);
    }
  }
  expect(problems).toEqual([]);
}

export async function waitForFrames(page: Page, count: number): Promise<void> {
  await page.evaluate(async (frames) => {
    for (let i = 0; i < frames; i++) {
      await new Promise((resolve) => requestAnimationFrame(resolve));
    }
  }, count);
}

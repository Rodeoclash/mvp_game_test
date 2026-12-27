import { expect, type Page } from "@playwright/test";

// Software rendering is slow, and time in the sandbox slows down with it.
export const PHASE_TIMEOUT_MS = 30_000;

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

export async function expectPhase(page: Page, phase: string): Promise<void> {
  await expect(page.getByTestId("phase")).toHaveText(phase, {
    timeout: PHASE_TIMEOUT_MS,
  });
}

/**
 * Makes the page believe that the canvas, which the mouse is moved to, has the
 * pointer lock. The real mouse must not move after this, or the view turns.
 */
export async function fakeLock(page: Page): Promise<void> {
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
export async function moveMouse(page: Page, movementX: number, movementY = 0) {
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
 * Turns the wheel until the element `readout` says `text`: up is away from the
 * user, for a larger zone or a farther throw.
 */
export async function wheelTo(
  page: Page,
  readout: string,
  text: string,
  direction: "up" | "down",
): Promise<void> {
  const element = page.getByTestId(readout);
  await expect(async () => {
    if ((await element.textContent()) !== text) {
      await page.mouse.wheel(0, direction === "up" ? -100 : 100);
      await waitForFrames(page, 2);
    }
    await expect(element).toHaveText(text, { timeout: 1 });
  }).toPass({ intervals: [50], timeout: PHASE_TIMEOUT_MS });
}

/** Turns the view, in degrees. */
export async function look(
  page: Page,
  right: number,
  down: number,
): Promise<void> {
  const response = await page.request.get("/api/room");
  const { presentation } = await response.json();
  const pixelsPerDegree = 100 / presentation.mouse_sensitivity_cdeg_per_px;
  await moveMouse(page, right * pixelsPerDegree, down * pixelsPerDegree);
}

/** Puts the smallest zone under the crosshair. */
export async function placeZone(page: Page): Promise<void> {
  await fakeLock(page);
  await page.mouse.down();
  await page.mouse.up();
  await expect(page.getByTestId("zone-status")).toHaveText("live");
}

/** Arms a throw at the floor `degrees` below the horizon, ahead of the user. */
export async function armThrow(page: Page, degrees: number): Promise<void> {
  await look(page, 0, degrees);
  // The view reaches further down only as the turn is spent.
  await waitForFrames(page, 10);
  await page.keyboard.press("g");
  await expect(page.getByTestId("grenade-status")).toHaveText("armed");
}

export async function waitForFrames(page: Page, count: number): Promise<void> {
  await page.evaluate(async (frames) => {
    for (let i = 0; i < frames; i++) {
      await new Promise((resolve) => requestAnimationFrame(resolve));
    }
  }, count);
}

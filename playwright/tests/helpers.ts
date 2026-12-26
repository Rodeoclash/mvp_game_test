import { expect, type Page } from "@playwright/test";

// Software rendering is slow, and time in the sandbox slows down with it.
export const PHASE_TIMEOUT_MS = 30_000;

/** Collects everything that goes wrong in `page` from now on. */
export function watchProblems(page: Page): string[] {
  const problems: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") problems.push(message.text());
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
 * Makes the page believe that the canvas has the pointer lock. The real mouse
 * must not move after this, or the view turns.
 */
export async function fakeLock(page: Page): Promise<void> {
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

export async function waitForFrames(page: Page, count: number): Promise<void> {
  await page.evaluate(async (frames) => {
    for (let i = 0; i < frames; i++) {
      await new Promise((resolve) => requestAnimationFrame(resolve));
    }
  }, count);
}

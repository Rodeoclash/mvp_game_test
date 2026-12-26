import { expect, type Page, test } from "@playwright/test";

// Software rendering is slow, and time in the sandbox slows down with it.
const PHASE_TIMEOUT_MS = 30_000;

test.describe.configure({ timeout: 90_000 });

let problems: string[];

test.beforeEach(async ({ page }) => {
  problems = [];
  page.on("console", (message) => {
    if (message.type() === "error") problems.push(message.text());
  });
  page.on("pageerror", (error) => problems.push(error.message));
  await page.goto("/sandbox");
  await expectPhase(page, "PLANNING");
});

test.afterEach(() => {
  expect(problems).toEqual([]);
});

async function expectPhase(page: Page, phase: string): Promise<void> {
  await expect(page.getByTestId("phase")).toHaveText(phase, {
    timeout: PHASE_TIMEOUT_MS,
  });
}

async function ticksUsed(page: Page): Promise<number> {
  return Number(await page.getByTestId("ticks-used").textContent());
}

async function position(page: Page): Promise<number[]> {
  const text = await page.getByTestId("ghost-position").textContent();
  return (text ?? "").split(" ").map(Number);
}

/** Holds `key` until the plan has at least `ticks` ticks. */
async function holdUntil(page: Page, key: string, ticks: number) {
  await page.keyboard.down(key);
  await expect
    .poll(() => ticksUsed(page), { timeout: PHASE_TIMEOUT_MS })
    .toBeGreaterThanOrEqual(ticks);
  await page.keyboard.up(key);
}

/** Moves the mouse as if the canvas had the pointer lock. */
async function moveMouse(page: Page, movementX: number, movementY = 0) {
  await page.evaluate(
    ([x, y]) => {
      const canvas = document.querySelector("canvas");
      Object.defineProperty(document, "pointerLockElement", {
        configurable: true,
        get: () => canvas,
      });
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

async function waitForFrames(page: Page, count: number): Promise<void> {
  await page.evaluate(async (frames) => {
    for (let i = 0; i < frames; i++) {
      await new Promise((resolve) => requestAnimationFrame(resolve));
    }
  }, count);
}

test("no input spends no time", async ({ page }) => {
  await expect(page.locator("canvas")).toBeVisible();
  await waitForFrames(page, 20);
  expect(await ticksUsed(page)).toBe(0);
  await expect(page.getByTestId("ticks-per-slice")).toHaveText("60");
});

test("holding W walks for the whole slice and R rewinds", async ({ page }) => {
  const [startX, , startZ] = await position(page);
  await holdUntil(page, "w", 60);
  await waitForFrames(page, 5);
  expect(await ticksUsed(page)).toBe(60);
  const [x, , z] = await position(page);
  expect(Math.abs(z - startZ + 7)).toBeLessThan(0.1);
  expect(x).toBeCloseTo(startX, 1);
  await expect(page.getByTestId("timeline-segment")).toHaveAttribute(
    "data-kind",
    "moving",
  );

  await page.keyboard.press("r");
  await expect(page.getByTestId("ticks-used")).toHaveText("0");
  expect((await position(page))[2]).toBeCloseTo(startZ, 1);
});

test("Enter plays the slice and V plays it again", async ({ page }) => {
  await holdUntil(page, "w", 20);
  await waitForFrames(page, 5);
  const planned = await position(page);

  await page.keyboard.press("Enter");
  await expectPhase(page, "ACTION");
  await expect(page.getByTestId("slice-index")).toHaveText("0");
  await expectPhase(page, "PLANNING");
  await expect(page.getByTestId("slice-index")).toHaveText("1");
  expect(await ticksUsed(page)).toBe(0);
  const kept = await position(page);
  for (const [axis, value] of planned.entries()) {
    expect(Math.abs(kept[axis] - value)).toBeLessThan(0.02);
  }

  await holdUntil(page, "f", 5);
  await waitForFrames(page, 2);
  const waited = await ticksUsed(page);
  await page.keyboard.press("v");
  await expectPhase(page, "REPLAY");
  await expectPhase(page, "PLANNING");
  expect(await ticksUsed(page)).toBe(waited);
});

test("a mouse turn costs time at the turn-rate cap", async ({
  page,
  request,
}) => {
  const { tuning } = await (await request.get("/api/sandbox")).json();
  const { tick_rate, turn_rate_deg_per_s } = tuning.sim;
  const quarterTurn = 9000 / tuning.presentation.mouse_sensitivity_cdeg_per_px;
  await moveMouse(page, -quarterTurn);

  const ticks = (90 / turn_rate_deg_per_s) * tick_rate;
  await expect(page.getByTestId("ticks-used")).toHaveText(String(ticks));
  await waitForFrames(page, 5);
  expect(await ticksUsed(page)).toBe(ticks);
  await expect(page.getByTestId("timeline-segment").first()).toHaveAttribute(
    "data-kind",
    "turning",
  );

  // Facing west now.
  const [startX] = await position(page);
  await holdUntil(page, "w", ticks + 5);
  expect((await position(page))[0]).toBeLessThan(startX);
});

test("a slow turn costs as much as a fast one", async ({ page, request }) => {
  test.setTimeout(180_000);
  const { tuning } = await (await request.get("/api/sandbox")).json();
  const { tick_rate, turn_rate_deg_per_s } = tuning.sim;
  // 100 degrees to the right is not a whole number of ticks.
  const degrees = 100;
  const pixels =
    (degrees * 100) / tuning.presentation.mouse_sensitivity_cdeg_per_px;
  const ticks = (degrees / turn_rate_deg_per_s) * tick_rate;

  const turnAndWalk = async (steps: number) => {
    await page.reload();
    await expectPhase(page, "PLANNING");
    for (let i = 0; i < steps; i++) {
      await moveMouse(page, pixels / steps);
      await waitForFrames(page, 1);
    }
    const used = page.getByTestId("ticks-used");
    await expect(used).toHaveText(String(Math.floor(ticks)));
    await waitForFrames(page, 5);
    await expect(used).toHaveText(String(Math.floor(ticks)));
    // Committing spends one more tick on the rest of the turn.
    await page.keyboard.press("Enter");
    await expectPhase(page, "ACTION");
    await expect(used).toHaveText(String(Math.ceil(ticks)));
    await expectPhase(page, "PLANNING");

    // The direction of a walk shows the yaw.
    const [startX, , startZ] = await position(page);
    await holdUntil(page, "w", 60);
    await waitForFrames(page, 5);
    const [x, , z] = await position(page);
    return (Math.atan2(x - startX, startZ - z) * 180) / Math.PI;
  };

  expect(Math.abs((await turnAndWalk(1)) - degrees)).toBeLessThan(0.3);
  expect(Math.abs((await turnAndWalk(50)) - degrees)).toBeLessThan(0.3);
});

test("the tuning panel applies, refuses and resets", async ({ page }) => {
  const field = (name: string) => page.locator(`input[name="${name}"]`);
  const status = page.getByTestId("tuning-status");
  await holdUntil(page, "w", 10);
  await waitForFrames(page, 2);
  const used = await ticksUsed(page);

  await page.keyboard.press("Backquote");
  await field("sim.move_speed").fill("-1");
  await page.getByTestId("tuning-apply").click();
  await expect(status).toHaveText("bad_config");
  await field("sim.move_speed").fill("7");
  await field("presentation.playback_speed").fill("0");
  await page.getByTestId("tuning-apply").click();
  await expect(status).toHaveText("bad_presentation: playback_speed");
  expect(await ticksUsed(page)).toBe(used);

  await field("presentation.playback_speed").fill("1");
  await field("sim.action_seconds").fill("0.5");
  await page.keyboard.press("Enter");
  await expect(status).toContainText("Applied");
  await expect(page.getByTestId("ticks-per-slice")).toHaveText("30");
  await expect(page.getByTestId("ticks-used")).toHaveText("0");

  await page.reload();
  await expectPhase(page, "PLANNING");
  await expect(page.getByTestId("ticks-per-slice")).toHaveText("30");
  await page.keyboard.press("Backquote");
  await expect(field("sim.action_seconds")).toHaveValue("0.5");
  await page.getByTestId("tuning-reset").click();
  await expect(page.getByTestId("ticks-per-slice")).toHaveText("60");
  await page.keyboard.press("Backquote");
  await expect(page.getByTestId("tuning-panel")).toBeHidden();
});

test("screenshots", async ({ page, request }, testInfo) => {
  const shoot = (name: string) =>
    page.screenshot({
      path: `test-results/sandbox-${name}-${testInfo.project.name}.png`,
    });
  const { tuning } = await (await request.get("/api/sandbox")).json();
  const pixelsPerDegree =
    100 / tuning.presentation.mouse_sensitivity_cdeg_per_px;
  await holdUntil(page, "w", 15);
  // Turns round to look back along the path.
  await moveMouse(page, 170 * pixelsPerDegree, 25 * pixelsPerDegree);
  await expect
    .poll(() => ticksUsed(page), { timeout: PHASE_TIMEOUT_MS })
    .toBeGreaterThanOrEqual(40);
  await waitForFrames(page, 5);
  await shoot("planning");
  await page.keyboard.press("Backquote");
  await expect(page.getByTestId("tuning-panel")).toBeVisible();
  await shoot("tuning");
});

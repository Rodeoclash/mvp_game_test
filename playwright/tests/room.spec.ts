import { type Browser, expect, type Page, test } from "@playwright/test";
import {
  expectPhase,
  moveMouse,
  PHASE_TIMEOUT_MS,
  waitForFrames,
  watchProblems,
} from "./helpers";

test.describe.configure({ timeout: 120_000 });

// Each player has a window, and Firefox stops drawing the one that is covered.
test.skip(({ browserName }) => browserName === "firefox");

/** Opens `url` as someone new, with a browser profile of their own. */
async function newPlayer(browser: Browser, url: string) {
  const context = await browser.newContext();
  const page = await context.newPage();
  const problems = watchProblems(page);
  await page.goto(url);
  return { page, problems };
}

async function join(page: Page, name: string): Promise<void> {
  await page.getByTestId("room-name").fill(name);
  await page.getByTestId("room-join").click();
  await expect(page.getByTestId("room-lobby")).toBeVisible();
}

async function expectSlice(page: Page, index: number): Promise<void> {
  await expect(page.getByTestId("slice-index")).toHaveText(String(index), {
    timeout: PHASE_TIMEOUT_MS,
  });
}

test("two players meet in the lobby and play a slice", async ({
  browser,
}, testInfo) => {
  const shoot = (page: Page, name: string) =>
    page.screenshot({
      path: `test-results/room-${name}-${testInfo.project.name}.png`,
    });
  const ann = await newPlayer(browser, "/");
  await ann.page.getByTestId("create-room").click();
  await join(ann.page, "Ann");
  await expect(ann.page.getByTestId("lobby-need")).toContainText("1 more");
  const link = await ann.page.getByTestId("lobby-link").inputValue();
  const bob = await newPlayer(browser, link);
  await join(bob.page, "Bob");
  const pages = [ann.page, bob.page];

  for (const page of pages) {
    await expect(page.getByTestId("lobby-player")).toHaveCount(2);
  }
  await ann.page.getByTestId("lobby-ready").click();
  for (const page of pages) {
    await expect(page.getByTestId("lobby-player").first()).toHaveAttribute(
      "data-ready",
      "true",
    );
  }
  await shoot(bob.page, "lobby");
  await bob.page.getByTestId("lobby-ready").click();

  for (const page of pages) {
    await expectPhase(page, "PLANNING");
    await expectSlice(page, 0);
    await expect(page.getByTestId("player")).toHaveCount(1);
    await expect(page.getByTestId("player")).toHaveAttribute(
      "data-alive",
      "true",
    );
  }
  await expect(ann.page.getByTestId("own-name")).toHaveText("Ann");
  await expect(ann.page.getByTestId("player")).toContainText("Bob");

  // Bob starts far to the right of Ann.
  const { presentation } = await (
    await ann.page.request.get("/api/room")
  ).json();
  const pixelsPerDegree = 100 / presentation.mouse_sensitivity_cdeg_per_px;
  await moveMouse(ann.page, 90 * pixelsPerDegree);
  await expect(ann.page.getByTestId("ticks-used")).toHaveText("15");
  await waitForFrames(ann.page, 5);
  await shoot(ann.page, "planning");

  await ann.page.keyboard.press("Enter");
  await expect(ann.page.getByTestId("ready-state")).toHaveAttribute(
    "data-ready",
    "true",
  );
  await expect(bob.page.getByTestId("player")).toContainText("ready");
  await bob.page.keyboard.press("Enter");
  for (const page of pages) {
    await expectPhase(page, "ACTION");
  }
  for (const page of pages) {
    await expectPhase(page, "PLANNING");
    await expectSlice(page, 1);
  }
  await ann.page.keyboard.down("Tab");
  await expect(ann.page.getByTestId("scoreboard-row")).toHaveCount(2);
  await shoot(ann.page, "scoreboard");
  await ann.page.keyboard.up("Tab");
  await expect(ann.page.getByTestId("scoreboard")).toBeHidden();

  expect([...ann.problems, ...bob.problems]).toEqual([]);
});

test("a room that does not exist offers a new one", async ({ page }) => {
  const response = await page.goto("/r/nonsense");
  expect(response?.status()).toBe(404);
  await page.getByTestId("create-room").click();
  await expect(page.getByTestId("room-name-form")).toBeVisible();
});

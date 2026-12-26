import { expect, type Locator, type Page } from "@playwright/test";
import {
  expectPhase,
  holdUntil,
  look,
  PHASE_TIMEOUT_MS,
  placeZone,
  position,
  waitForFrames,
} from "./helpers";
import {
  cover,
  expectPlanning,
  hashOf,
  playSlice,
  pressReady,
  startMatch,
  test,
} from "./players";

test.describe.configure({ timeout: 120_000 });

/** How far `page` is from `[x, y, z]`, in metres. */
async function distanceTo(page: Page, [x, y, z]: number[]): Promise<number> {
  const [ownX, ownY, ownZ] = await position(page);
  return Math.hypot(ownX - x, ownY - y, ownZ - z);
}

/** Turns a quarter to the right, or to the left. */
async function turn(page: Page, side: "right" | "left"): Promise<void> {
  await look(page, side === "right" ? 90 : -90, 0);
  // Walking before the turn is over would lead through a curve.
  await expect(page.getByTestId("ticks-used")).toHaveText("15");
}

/** Walks for `ticks` ticks, and returns where that leads. */
async function walk(page: Page, ticks: number): Promise<number[]> {
  await holdUntil(page, "w", ticks);
  await waitForFrames(page, 5);
  return position(page);
}

/**
 * Follows the health that `shown` says, and returns a function for the lowest
 * so far. A player who is killed is back at full health in the next slice.
 */
async function trackHealth(shown: Locator): Promise<() => Promise<number>> {
  await shown.evaluate((element: HTMLElement) => {
    const track = () => {
      const health = Number(element.dataset.health ?? element.textContent);
      const lowest = Number(element.dataset.lowest ?? health);
      const next = String(Math.min(lowest, health));
      if (next !== element.dataset.lowest) element.dataset.lowest = next;
    };
    track();
    new MutationObserver(track).observe(element, {
      attributes: true,
      childList: true,
    });
  });
  return async () => Number(await shown.getAttribute("data-lowest"));
}

test("two players meet in the lobby, walk, and agree on the outcome", async ({
  lobbyOf,
}, testInfo) => {
  const shoot = (page: Page, name: string) =>
    page.screenshot({
      path: `test-results/room-${name}-${testInfo.project.name}.png`,
    });
  const pages = await lobbyOf("Ann", "Bob");
  const [ann, bob] = pages;
  await ann.getByTestId("lobby-ready").click();
  for (const page of pages) {
    await expect(page.getByTestId("lobby-player").first()).toHaveAttribute(
      "data-ready",
      "true",
    );
  }
  await shoot(bob, "lobby");
  await bob.getByTestId("lobby-ready").click();
  await expectPlanning(pages, 0);
  await expect(ann.getByTestId("own-name")).toHaveText("Ann");
  await expect(ann.getByTestId("player")).toContainText("Bob");
  await expect(bob.getByTestId("player")).toContainText("Ann");

  // Bob starts far to the right of Ann.
  await turn(ann, "right");
  const annPlanned = await walk(ann, 30);
  const bobPlanned = await walk(bob, 20);
  await shoot(ann, "planning");

  await pressReady(ann);
  await expect(bob.getByTestId("player")).toContainText("ready");
  await bob.keyboard.press("Enter");
  for (const page of pages) await expectPhase(page, "ACTION");
  await expectPlanning(pages, 1);
  expect(await distanceTo(ann, annPlanned)).toBeLessThan(0.02);
  expect(await distanceTo(bob, bobPlanned)).toBeLessThan(0.02);

  await ann.keyboard.down("Tab");
  await expect(ann.getByTestId("scoreboard-row")).toHaveCount(2);
  await shoot(ann, "scoreboard");
  await ann.keyboard.up("Tab");
  await expect(ann.getByTestId("scoreboard")).toBeHidden();
});

test("nobody can join a match in progress", async ({ matchOf, newPage }) => {
  const [ann] = await matchOf("Ann", "Bob");
  const cid = await newPage(ann.url());
  await cid.getByTestId("room-name").fill("Cid");
  await cid.getByTestId("room-join").click();
  await expect(cid.getByTestId("room-refused")).toBeVisible();
  await expect(cid.getByTestId("room-message")).toContainText(
    "Game in progress",
  );
  await expect(ann.getByTestId("player")).toHaveCount(1);
});

test("a player who reloads is back in the match", async ({ matchOf }) => {
  const pages = await matchOf("Ann", "Bob");
  const [ann, bob] = pages;
  await walk(bob, 20);
  await playSlice(pages, 0);
  const before = await position(bob);
  const hash = await hashOf(bob);

  await bob.reload();
  await expectPlanning(pages, 1);
  expect(await hashOf(bob)).toBe(hash);
  expect(await position(bob)).toEqual(before);
  await expect(bob.getByTestId("own-name")).toHaveText("Bob");
  await expect(ann.getByTestId("player")).not.toContainText("disconnected");

  const planned = await walk(bob, 20);
  await playSlice(pages, 1);
  expect(await distanceTo(bob, planned)).toBeLessThan(0.02);
});

test("players who walk into each other stop", async ({ matchOf, request }) => {
  const { tuning } = await (await request.get("/api/sandbox")).json();
  const width = 2 * tuning.sim.player_radius;
  const pages = await matchOf("Ann", "Bob");
  const [ann, bob] = pages;
  // They start 32 m apart, and get 7 m further with each slice.
  await turn(ann, "right");
  await turn(bob, "left");
  for (let slice = 0; slice < 4; slice++) {
    await Promise.all(pages.map((page) => walk(page, 60)));
    await playSlice(pages, slice);
  }
  const [annX, , annZ] = await position(ann);
  const [bobX, , bobZ] = await position(bob);
  expect(annX).toBeLessThan(bobX);
  const distance = Math.hypot(bobX - annX, bobZ - annZ);
  expect(distance).toBeGreaterThan(width - 0.01);
  // Less than a step of each is left between them.
  expect(distance).toBeLessThan(width + 0.3);
});

test("a player in a zone is shot, and both see it", async ({ matchOf }) => {
  const pages = await matchOf("Ann", "Bob");
  const [ann, bob] = pages;
  const seenByAnn = await trackHealth(ann.getByTestId("player"));
  const seenByBob = await trackHealth(bob.getByTestId("health"));
  const fullHealth = await seenByAnn();
  expect(await seenByBob()).toBe(fullHealth);
  await turn(ann, "right");
  // At the middle of Bob, 0.7 m below the eye and 32 m away.
  await look(ann, 0, 1.25);
  await placeZone(ann);

  // A shot can miss, but hardly all of them.
  for (let slice = 0; slice < 3; slice++) {
    await playSlice(pages, slice);
    if ((await seenByAnn()) < fullHealth) break;
    await ann.keyboard.press("e");
  }
  expect(await seenByAnn()).toBeLessThan(fullHealth);
  expect(await seenByBob()).toBeLessThan(fullHealth);
  const health = await bob.getByTestId("health").textContent();
  await expect(ann.getByTestId("player")).toHaveAttribute(
    "data-health",
    String(health),
  );
  await expect(ann.getByTestId("events")).toContainText("you hit Bob");
  await expect(bob.getByTestId("events")).toContainText("Ann hit you");
});

test.describe("when the clocks run out", () => {
  test.use({ isQuick: true });

  test("the last draft of a player who is not ready counts", async ({
    matchOf,
  }) => {
    const pages = await matchOf("Ann", "Bob");
    const [ann, bob] = pages;
    await pressReady(ann);
    const start = await position(bob);
    const planned = await walk(bob, 20);
    await expectPlanning(pages, 1);
    expect(await distanceTo(bob, planned)).toBeLessThan(0.02);
    expect(await distanceTo(bob, start)).toBeGreaterThan(2);
  });

  test("a player whose window was covered is in the current slice", async ({
    matchOf,
  }) => {
    const pages = await matchOf("Ann", "Bob");
    const [ann, bob] = pages;
    const planned = await walk(ann, 20);
    const uncover = await cover(ann);
    // Goes on without Ann, at the pace of the clock.
    await expectPlanning([bob], 2);
    await expect(ann.getByTestId("slice-index")).toHaveText("0");
    await expect(bob.getByTestId("player")).not.toContainText("disconnected");

    await uncover();
    await expectPlanning(pages, 2);
    // The draft from before still counted.
    expect(await distanceTo(ann, planned)).toBeLessThan(0.02);
    const next = await walk(ann, 10);
    await playSlice(pages, 2);
    expect(await distanceTo(ann, next)).toBeLessThan(0.02);
  });

  test("a match ends in the lobby, where the next one starts", async ({
    matchOf,
  }) => {
    const pages = await matchOf("Ann", "Bob");
    for (const page of pages) {
      await expect(page.getByTestId("room-result")).toBeVisible({
        timeout: 2 * PHASE_TIMEOUT_MS,
      });
      const result = page.getByTestId("room-result");
      await expect(result.getByTestId("result-winners")).toHaveText(
        "Ann and Bob share the win",
      );
      await expect(result.getByTestId("result-score")).toHaveCount(2);
      await page.getByTestId("result-continue").click();
      await expect(page.getByTestId("room-lobby")).toBeVisible();
      await expect(page.getByTestId("lobby-last-result")).toBeVisible();
      await expect(page.getByTestId("lobby-ready")).toHaveText("Ready");
    }
    await startMatch(pages);
  });
});

test("a room that does not exist offers a new one", async ({ page }) => {
  const response = await page.goto("/r/nonsense");
  expect(response?.status()).toBe(404);
  await page.getByTestId("create-room").click();
  await expect(page.getByTestId("room-name-form")).toBeVisible();
});

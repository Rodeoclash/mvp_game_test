import { expect, type Locator, type Page } from "@playwright/test";
import {
  armThrow,
  bandsOf,
  between,
  distanceTo,
  drawnArc,
  drawnTrails,
  expectNoOverlaps,
  expectPhase,
  FUSE_TICKS,
  holdUntil,
  look,
  lowerZone,
  PHASE,
  PHASE_TIMEOUT_MS,
  placeZone,
  position,
  SLICE_TICKS,
  seeFrame,
  tapFor,
  waitForFrames,
} from "./helpers";
import {
  addBot,
  chooseLevel,
  cover,
  expectPlanning,
  hashOf,
  playSlice,
  pressReady,
  startMatch,
  test,
} from "./players";

test.describe.configure({ timeout: 120_000 });
// Most tests walk by its places.
test.use({ level: "office01" });

/**
 * Moves the second player to join and the third sideways, out of the corners
 * where they start. They then look at each other from 34 m apart, through the
 * doors on both sides of the south room.
 */
async function faceEachOther(bob: Page, cid: Page): Promise<void> {
  // They start at (17, 17.5) looking west and at (-17, 17.5) looking east. The
  // doors are open from z = 12.5 to 14.5 and from 12 to 14. So 24 ticks of
  // 10.5 m/s north, which are 4.2 m, lead to a line through both.
  await Promise.all([tapFor(bob, "KeyD", 24), tapFor(cid, "KeyA", 24)]);
  // The shown position follows the ghost a frame or two later.
  await expect.poll(() => distanceTo(bob, [17, 0, 13.3])).toBeLessThan(0.05);
  await expect.poll(() => distanceTo(cid, [-17, 0, 13.3])).toBeLessThan(0.05);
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

  // Which takes 7 ticks, and the rest comes with the walk.
  await look(ann, 90, 0);
  await expect(ann.getByTestId("ticks-used")).toHaveText("7");
  const annPlanned = await walk(ann, 30);
  const bobPlanned = await walk(bob, 20);
  await shoot(ann, "planning");

  await pressReady(ann);
  await expect(bob.getByTestId("player")).toContainText("ready");
  const action = pages.map((page) => seeFrame(page, { [PHASE]: "ACTION" }));
  await bob.keyboard.press("Enter");
  await Promise.all(action);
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
  const pages = await matchOf("Ann", "Bob", "Cid");
  const [, bob, cid] = pages;
  await faceEachOther(bob, cid);
  // Each walks 11.55 m in what is left of the first slice, and they meet in the
  // next. The last slice is spent pushing. Nobody ever stands still, so there is
  // no burst.
  for (let slice = 0; slice < 3; slice++) {
    await Promise.all([bob, cid].map((page) => walk(page, SLICE_TICKS)));
    await playSlice(pages, slice);
  }
  const [bobX, , bobZ] = await position(bob);
  const [cidX, , cidZ] = await position(cid);
  expect(cidX).toBeLessThan(bobX);
  const distance = Math.hypot(bobX - cidX, bobZ - cidZ);
  expect(distance).toBeGreaterThan(width - 0.01);
  // Less than a step of each, which is 0.175 m, is left between them.
  expect(distance).toBeLessThan(width + 0.35);
});

test("others see who moves in a burst", async ({ matchOf }, testInfo) => {
  const pages = await matchOf("Ann", "Bob", "Cid");
  const [, bob, cid] = pages;
  await faceEachOther(bob, cid);
  await playSlice(pages, 0);
  await playSlice(pages, 1);
  await expect(bob.getByTestId("burst-left")).toHaveText("1.50");
  // From x = 17 to -6.625, and Cid is at -17.
  const planned = await walk(bob, SLICE_TICKS);
  expect(await distanceTo(bob, [-6.625, 0, 13.3])).toBeLessThan(0.05);

  const bobsRow = '[data-testid="player"][data-player="1"]';
  const row = cid.locator(bobsRow);
  await expect(row).not.toContainText("burst");
  for (const page of pages.slice(0, -1)) await pressReady(page);
  // It lasts for the three seconds of the playback.
  const burst = seeFrame(cid, { [bobsRow]: "burst" });
  await cid.keyboard.press("Enter");
  await burst;
  await cid.screenshot({
    path: `test-results/room-burst-${testInfo.project.name}.png`,
  });
  await expectPlanning(pages, 3);
  await expect(row).not.toContainText("burst");
  expect(await distanceTo(bob, planned)).toBeLessThan(0.02);
});

test("a player in a zone is shot, and both see it", async ({ matchOf }) => {
  const pages = await matchOf("Ann", "Bob", "Cid");
  const [, bob, cid] = pages;
  const bobsRow = cid.locator('[data-testid="player"][data-player="1"]');
  const seenByCid = await trackHealth(bobsRow);
  const seenByBob = await trackHealth(bob.getByTestId("health"));
  const fullHealth = await seenByCid();
  expect(await seenByBob()).toBe(fullHealth);
  await faceEachOther(bob, cid);
  await playSlice(pages, 0);
  expect(await seenByCid()).toBe(fullHealth);
  // At the middle of Bob, 0.7 m below the eye and 34 m away.
  await look(cid, 0, 1.18);
  await placeZone(cid);

  // The first shot can come late in the slice, with its hit in the next one.
  for (let slice = 1; slice < 4; slice++) {
    await playSlice(pages, slice);
    if ((await seenByCid()) < fullHealth) break;
    await cid.keyboard.press("e");
  }
  expect(await seenByCid()).toBeLessThan(fullHealth);
  expect(await seenByBob()).toBeLessThan(fullHealth);
  const health = await bob.getByTestId("health").textContent();
  await expect(bobsRow).toHaveAttribute("data-health", String(health));
  await expect(cid.getByTestId("events")).toContainText("you hit Bob");
  await expect(bob.getByTestId("events")).toContainText("Cid hit you");
});

test("everyone in the lobby can add and remove bots", async ({
  lobbyOf,
}, testInfo) => {
  const pages = await lobbyOf("Ann", "Bob");
  const [ann, bob] = pages;
  await addBot(ann, "rusher");
  await addBot(bob, "rusher");
  await addBot(bob, "camper");
  for (const page of pages) {
    const players = page.getByTestId("lobby-player");
    await expect(players).toHaveCount(5);
    const bots = page.locator('[data-testid="lobby-player"][data-bot]');
    await expect(bots).toHaveCount(3);
    await expect(bots.nth(0)).toContainText("Bot Rusher");
    await expect(bots.nth(1)).toContainText("Bot Rusher 2");
    await expect(bots.nth(2)).toContainText("Bot Camper");
    await expect(bots.nth(2)).toHaveAttribute("data-ready", "true");
    // Only bots can be removed.
    await expect(page.getByTestId("lobby-remove-bot")).toHaveCount(3);
  }
  await ann.screenshot({
    path: `test-results/room-bots-${testInfo.project.name}.png`,
  });

  await addBot(ann, "sieger");
  await expect(ann.getByTestId("lobby-player")).toHaveCount(6);
  await ann.getByTestId("lobby-add-bot").click();
  await expect(ann.getByTestId("room-message")).toContainText("full");
  await expect(ann.getByTestId("lobby-player")).toHaveCount(6);

  // One that the other player added.
  await ann.getByRole("button", { name: "Remove Bot Camper" }).click();
  for (const page of pages) {
    await expect(page.getByTestId("lobby-player")).toHaveCount(5);
    await expect(page.getByTestId("lobby-players")).not.toContainText(
      "Bot Camper",
    );
  }
});

test.describe("in a new room", () => {
  test.use({ level: null });

  test("everyone in the lobby can choose the level", async ({ lobbyOf }) => {
    const pages = await lobbyOf("Ann", "Bob");
    const [ann, bob] = pages.map((page) => page.getByTestId("lobby-map"));
    await expect(ann).toHaveValue("office02");
    await expect(ann.locator("option")).toHaveText([
      "Office HQ, three floors",
      "Office",
      "Campus, two floors",
    ]);
    await ann.selectOption("campus01");
    await expect(bob).toHaveValue("campus01");
    await bob.selectOption("office01");
    await expect(ann).toHaveValue("office01");
  });
});

test("a match against an adaptive bot on the campus", async ({
  lobbyOf,
}, testInfo) => {
  const pages = await lobbyOf("Ann");
  const [ann] = pages;
  await chooseLevel(ann, "campus01");
  await addBot(ann, "adaptive");
  await startMatch(pages);
  await expect(ann.getByTestId("player")).toContainText("Bot Adaptive");
  // In a walled corner outside, where no place of the office is.
  expect(await distanceTo(ann, [-31.5, 0, 27.5])).toBeLessThan(0.05);
  await ann.screenshot({
    path: `test-results/room-campus-outside-${testInfo.project.name}.png`,
  });

  await tapFor(ann, "KeyW", 20);
  await waitForFrames(ann, 5);
  expect(await distanceTo(ann, [-31.5, 0, 24])).toBeLessThan(0.05);
  await playSlice(pages, 0);
  expect(await distanceTo(ann, [-31.5, 0, 24])).toBeLessThan(0.05);

  // Loads the same level again.
  await ann.reload();
  await expectPlanning(pages, 1);
  expect(await distanceTo(ann, [-31.5, 0, 24])).toBeLessThan(0.05);
  await playSlice(pages, 1);
  await playSlice(pages, 2);
});

test("the campus from its gallery", async ({ lobbyOf, newPage }, testInfo) => {
  test.setTimeout(240_000);
  const [ann] = await lobbyOf("Ann");
  await chooseLevel(ann, "campus01");
  // With three bots before him, Bob is the fifth player, who starts upstairs.
  // Campers never walk, and none of them sees Ann or Bob on his way.
  for (let bots = 0; bots < 3; bots++) await addBot(ann, "camper");
  const bob = await newPage(await ann.getByTestId("lobby-link").inputValue());
  await bob.getByTestId("room-name").fill("Bob");
  await bob.getByTestId("room-join").click();
  const pages = [ann, bob];
  for (const page of pages) {
    await expect(page.getByTestId("lobby-player")).toHaveCount(5);
  }
  await startMatch(pages);
  expect(await distanceTo(bob, [-17, 3.5, 5.8])).toBeLessThan(0.05);

  // Out of the room by its south door, and through the next one to the gallery.
  // That fills the slice, so there is no burst in the next one.
  await tapFor(bob, "KeyS", 24);
  await tapFor(bob, "KeyD", 44);
  await tapFor(bob, "KeyW", SLICE_TICKS - 68);
  await playSlice(pages, 0);
  expect(await distanceTo(bob, [-9.3, 3.5, 6.15])).toBeLessThan(0.05);
  await tapFor(bob, "KeyW", 12);
  await tapFor(bob, "KeyD", 16);
  await playSlice(pages, 1);
  expect(await distanceTo(bob, [-6.5, 3.5, 4.05])).toBeLessThan(0.05);

  // Across the lobby, down to its floor.
  await look(bob, 90, 20);
  await waitForFrames(bob, 5);
  await bob.screenshot({
    path: `test-results/room-campus-gallery-${testInfo.project.name}.png`,
  });
});

test("the arc of a throw follows the view in a room", async ({ matchOf }) => {
  const [ann] = await matchOf("Ann", "Bob");
  // She looks east from (-16, -14).
  await armThrow(ann, 0);
  const level = await drawnArc(ann);
  expect(level.points).toBe(FUSE_TICKS);
  expect(between(level.end, [-0.4, 0.05, -14])).toBeLessThan(0.3);
  await look(ann, 0, -12);
  const up = await drawnArc(ann);
  // It comes back a little from the wall at x = 12.
  expect(between(up.end, [10.47, 0.05, -14])).toBeLessThan(0.1);
  // 12 degrees a tick.
  await expect(ann.getByTestId("ticks-used")).toHaveText("1");
});

test("nothing overlaps in the HUD of a full room", async ({
  lobbyOf,
}, testInfo) => {
  const pages = await lobbyOf("Ann");
  const [ann] = pages;
  for (let bots = 0; bots < 5; bots++) await addBot(ann, "camper");
  await startMatch(pages);
  await expect(ann.getByTestId("player")).toHaveCount(5);
  for (const [width, height] of [
    [960, 540],
    [1280, 720],
  ]) {
    await ann.setViewportSize({ width, height });
    await expect(ann.getByTestId("help")).toBeHidden();
    await expectNoOverlaps(ann);
    await ann.keyboard.press("h");
    await expect(ann.getByTestId("help")).toBeVisible();
    await expectNoOverlaps(ann);
    await ann.keyboard.press("h");
    await waitForFrames(ann, 3);
    await ann.screenshot({
      path: `test-results/room-hud-${width}-${testInfo.project.name}.png`,
    });
  }
});

test("one player and a bot play a match", async ({ lobbyOf }) => {
  const pages = await lobbyOf("Ann");
  const [ann] = pages;
  await addBot(ann, "rusher");
  await startMatch(pages);
  const bot = ann.getByTestId("player");
  await expect(bot).toHaveCount(1);
  await expect(bot).toContainText("Bot Rusher");
  await expect(bot).toContainText("ready");
  await playSlice(pages, 0);
  await playSlice(pages, 1);
});

test("a trail shows where a player in sight went in the last slice", async ({
  matchOf,
}, testInfo) => {
  const pages = await matchOf("Ann", "Bob", "Cid");
  const [ann, bob, cid] = pages;
  expect(await drawnTrails(cid)).toEqual([]);
  await faceEachOther(bob, cid);
  await playSlice(pages, 0);
  // Bob came into sight on the way, and nobody has seen how he set out.
  const [arrival, ...rest] = await drawnTrails(cid);
  expect(rest).toEqual([]);
  expect(arrival).toMatchObject({ player: 1, died: false });
  expect(arrival.firstTick).toBeGreaterThan(0);
  expect(between(arrival.end, [17, 0, 13.3])).toBeLessThan(0.05);
  expect(between(arrival.start, arrival.end)).toBeLessThan(4);

  // West, towards Cid, who stands still.
  const start = await position(bob);
  await tapFor(bob, "KeyW", 20);
  await waitForFrames(bob, 5);
  const planned = await position(bob);
  await playSlice(pages, 1);
  const trails = await drawnTrails(cid);
  expect(trails).toHaveLength(1);
  const [walk] = trails;
  expect(walk).toMatchObject({ player: 1, died: false, firstTick: 0 });
  // It begins where the first tick led, at most a burst's 0.27 m on.
  expect(between(walk.start, start)).toBeLessThan(0.3);
  expect(between(walk.end, planned)).toBeLessThan(0.05);
  await cid.screenshot({
    path: `test-results/room-trail-${testInfo.project.name}.png`,
  });
  // Bob is not told of Cid, who did not move, nor Ann of anybody behind walls.
  expect(await drawnTrails(bob)).toEqual([]);
  expect(await drawnTrails(ann)).toEqual([]);

  await cid.keyboard.press("t");
  expect(await drawnTrails(cid)).toEqual([]);
  await cid.keyboard.press("t");
  expect(await drawnTrails(cid)).toEqual(trails);
});

test("a trail shows where a player had a zone up", async ({
  matchOf,
}, testInfo) => {
  const pages = await matchOf("Ann", "Bob", "Cid");
  const [, bob, cid] = pages;
  await faceEachOther(bob, cid);
  await playSlice(pages, 0);

  // Watches the floor in front of him, so that he does not shoot Cid. This turns
  // less than a tick can.
  await look(bob, 0, 10);
  await tapFor(bob, "KeyW", 20);
  await placeZone(bob);
  await tapFor(bob, "KeyW", 30);
  await lowerZone(bob);
  await tapFor(bob, "KeyW", 20);
  await waitForFrames(bob, 5);
  expect(await bandsOf(bob)).toMatchObject([{ start: 20, end: 50 }]);
  await expect(bob.getByTestId("ticks-used")).toHaveText("70");
  const planned = await position(bob);
  await bob.screenshot({
    path: `test-results/room-rhythm-${testInfo.project.name}.png`,
  });
  await playSlice(pages, 1);
  expect(await distanceTo(bob, planned)).toBeLessThan(0.02);

  const [trail, ...rest] = await drawnTrails(cid);
  expect(rest).toEqual([]);
  expect(trail).toMatchObject({ player: 1, firstTick: 0, watched: 30 });
  // To see it from the side.
  await tapFor(cid, "KeyW", 50);
  await tapFor(cid, "KeyD", 16);
  await look(cid, -20, 6);
  await waitForFrames(cid, 5);
  await cid.screenshot({
    path: `test-results/room-trail-watching-${testInfo.project.name}.png`,
  });
});

test("the planning timer runs on during a replay", async ({ matchOf }) => {
  const pages = await matchOf("Ann", "Bob");
  const [ann] = pages;
  await playSlice(pages, 0);
  await tapFor(ann, "KeyW", 10);
  await waitForFrames(ann, 5);
  const planned = await position(ann);
  const countdown = ann.getByTestId("countdown");
  const before = Number(await countdown.textContent());
  // It has a decimal point only while the clock runs.
  const replay = seeFrame(ann, {
    [PHASE]: "REPLAY",
    '[data-testid="countdown"]': ".",
  });
  await ann.keyboard.press("v");
  await replay;
  await expectPhase(ann, "PLANNING");
  // The replay takes three seconds.
  expect(Number(await countdown.textContent())).toBeLessThan(before - 2.9);
  await expect(ann.getByTestId("ticks-used")).toHaveText("10");
  expect(await position(ann)).toEqual(planned);
  await playSlice(pages, 1);
  expect(await distanceTo(ann, planned)).toBeLessThan(0.02);
});

test.describe("when the clocks run out", () => {
  test.use({ isQuick: true });
  test.describe.configure({ timeout: 240_000 });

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
    await expectPlanning([bob], 1);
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
        // The match takes a minute, and its last slice up to 17 seconds more.
        timeout: 5 * PHASE_TIMEOUT_MS,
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

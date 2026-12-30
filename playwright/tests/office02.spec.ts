import { expect, type Page } from "@playwright/test";
import {
  distanceTo,
  holdUntil,
  look,
  position,
  SLICE_TICKS,
  TICK_RATE,
  tapFor,
  ticksUsed,
  viewOf,
  waitForFrames,
  watchProblems,
} from "./helpers";
import { addBot, playSlice, startMatch, test } from "./players";

test.describe.configure({ timeout: 240_000 });

const MARKS = "objective extract_0 extract_1";

/** Metres that a player walks in a tick, without a burst. */
const STEP = 10.5 / TICK_RATE;

/** Half a turn takes 15 ticks. */
const TURN_TICKS = 15;

/** Ends the slice that `page`, the only one in the room, is planning. */
async function endSlice(page: Page): Promise<void> {
  const index = await page.getByTestId("slice-index").textContent();
  await playSlice([page], Number(index));
}

/** Walks to `[x, z]` in a straight line, for as many slices as that takes. */
async function walkTo(page: Page, [x, z]: number[]): Promise<void> {
  for (;;) {
    await waitForFrames(page, 5);
    const [ownX, , ownZ] = await position(page);
    const ticks = Math.round(Math.hypot(x - ownX, z - ownZ) / STEP);
    if (ticks < 2) return;
    if ((await ticksUsed(page)) >= SLICE_TICKS - TURN_TICKS) {
      await endSlice(page);
      continue;
    }
    const [yaw] = await viewOf(page);
    const target = (Math.atan2(ownX - x, ownZ - z) * 180) / Math.PI;
    const right = ((((yaw - target) % 360) + 540) % 360) - 180;
    if (Math.abs(right) > 0.5) await look(page, right, 0);
    if (ticks < SLICE_TICKS - (await ticksUsed(page))) {
      await tapFor(page, "KeyW", ticks);
    } else {
      await holdUntil(page, "w", SLICE_TICKS);
      await endSlice(page);
    }
  }
}

/** Lets `change` edit the JSON that `page` gets from `path`. */
async function editJson<T>(
  page: Page,
  path: string,
  change: (json: T) => void,
): Promise<void> {
  await page.route(`**${path}`, async (route) => {
    // Firefox accepts zstd, which Playwright cannot decode.
    const headers = { ...route.request().headers(), "accept-encoding": "gzip" };
    const response = await route.fetch({ headers });
    const json: T = await response.json();
    change(json);
    await route.fulfill({ response, json });
  });
}

test("a new room plays the office with a side at each end", async ({
  matchOf,
}, testInfo) => {
  const pages = await matchOf("Ann", "Bob");
  const [ann, bob] = pages;
  for (const page of pages) {
    await expect(page.getByTestId("view")).toHaveAttribute("data-marks", MARKS);
  }
  // Each is in the car park of their side, at any of its four spawns.
  const [annX, annY] = await position(ann);
  const [bobX, bobY] = await position(bob);
  expect(annX).toBeLessThan(-34);
  expect(bobX).toBeGreaterThan(34);
  expect([annY, bobY]).toEqual([0, 0]);
  await ann.screenshot({
    path: `test-results/office02-spawn-${testInfo.project.name}.png`,
  });
});

test("a player walks from the car park into the hall", async ({
  lobbyOf,
}, testInfo) => {
  const [ann] = await lobbyOf("Ann");
  const shoot = (name: string) =>
    ann.screenshot({
      path: `test-results/office02-${name}-${testInfo.project.name}.png`,
    });
  // It stays at the other end of the lot.
  await addBot(ann, "camper");
  await startMatch([ann]);
  const [x, , z] = await position(ann);
  // Past the van in front of each spawn, on the side of the extraction area.
  const gap = Math.sign(z) * (Math.abs(z) - 5);
  await walkTo(ann, [x, gap]);
  await walkTo(ann, [-47.5, gap]);
  await shoot("car-park");
  // Across the extraction area, and through the gate to the main entrance.
  await walkTo(ann, [-47.5, 1]);
  await walkTo(ann, [-32, 1]);
  await walkTo(ann, [-21, 1]);
  await shoot("hall");
  await endSlice(ann);
  expect(await distanceTo(ann, [-21, 0, 1])).toBeLessThan(2 * STEP);
});

// The sandbox starts at the first spawn of its map, whatever that is.
for (const { name, pos, yaw_cdeg } of [
  { name: "atrium", pos: [3.5, 0, 12.8], yaw_cdeg: 1000 },
  { name: "objective", pos: [0, 8, -12.8], yaw_cdeg: 18000 },
]) {
  test(`the ${name} of the office`, async ({ page }, testInfo) => {
    const problems = watchProblems(page);
    await editJson<{ map_path: string; tuning: { dummies: string[] } }>(
      page,
      "/api/sandbox",
      (json) => {
        json.map_path = "/maps/office02.json";
        json.tuning.dummies = [];
      },
    );
    await editJson<{ spawns: object[] }>(page, "/maps/office02.json", (json) => {
      json.spawns = [{ pos, yaw_cdeg }];
    });
    await page.goto("/sandbox");
    await expect(page.getByTestId("view")).toHaveAttribute("data-marks", MARKS);
    await waitForFrames(page, 5);
    // On a floor, and not inside of anything.
    expect(await distanceTo(page, pos)).toBeLessThan(0.05);
    await page.screenshot({
      path: `test-results/office02-${name}-${testInfo.project.name}.png`,
    });
    expect(problems).toEqual([]);
  });
}

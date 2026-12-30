import { expect, type Page, test } from "@playwright/test";
import {
  aimMeter,
  armThrow,
  between,
  drawnArc,
  drawnTrails,
  expectNoOverlaps,
  expectPhase,
  FUSE_TICKS,
  holdUntil,
  look,
  makeThrow,
  PHASE,
  PHASE_TIMEOUT_MS,
  placeZone,
  position,
  SLICE_TICKS,
  seeFrame,
  TICK_RATE,
  takeBackZone,
  tapFor,
  ticksUsed,
  viewOf,
  viewsApart,
  waitForFrames,
  watchProblems,
  wheelTo,
} from "./helpers";

test.describe.configure({ timeout: 90_000 });

let problems: string[];

test.beforeEach(async ({ page }) => {
  problems = watchProblems(page);
  await page.goto("/sandbox");
  await expectPhase(page, "PLANNING");
});

test.afterEach(() => {
  expect(problems).toEqual([]);
});

test("no input spends no time", async ({ page }) => {
  await expect(page.locator("canvas")).toBeVisible();
  await waitForFrames(page, 20);
  expect(await ticksUsed(page)).toBe(0);
  await expect(page.getByTestId("ticks-per-slice")).toHaveText(
    String(SLICE_TICKS),
  );
});

test("holding D walks for the whole slice and R rewinds", async ({ page }) => {
  const [startX, , startZ] = await position(page);
  await holdUntil(page, "d", SLICE_TICKS);
  await waitForFrames(page, 5);
  expect(await ticksUsed(page)).toBe(SLICE_TICKS);
  await expect(page.getByTestId("seconds-used")).toHaveText("1.50");
  const [x, , z] = await position(page);
  expect(Math.abs(x - startX - 15.75)).toBeLessThan(0.1);
  expect(z).toBeCloseTo(startZ, 1);
  await expect(page.getByTestId("timeline-segment")).toHaveAttribute(
    "data-kind",
    "moving",
  );

  await page.keyboard.press("r");
  await expect(page.getByTestId("ticks-used")).toHaveText("0");
  expect((await position(page))[0]).toBeCloseTo(startX, 1);
});

test("Enter plays the slice and V plays it again", async ({ page }) => {
  await holdUntil(page, "w", 20);
  await waitForFrames(page, 5);
  const planned = await position(page);

  const action = seeFrame(page, {
    [PHASE]: "ACTION",
    '[data-testid="slice-index"]': "0",
  });
  await page.keyboard.press("Enter");
  await action;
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
  const replay = seeFrame(page, { [PHASE]: "REPLAY" });
  await page.keyboard.press("v");
  await replay;
  await expectPhase(page, "PLANNING");
  expect(await ticksUsed(page)).toBe(waited);
});

test("turning on the spot takes time, and the meter shows it", async ({
  page,
}) => {
  const turning = page.locator(
    '[data-testid="timeline-segment"][data-kind="turning"]',
  );
  // 12 degrees a tick, and what is less than that waits for the next one.
  await look(page, 90, 0);
  await expect(page.getByTestId("ticks-used")).toHaveText("7");
  await expect(turning).toHaveAttribute("data-ticks", "7");
  // However slowly the hand moves.
  for (let i = 0; i < 6; i++) await look(page, 1, 0);
  await expect(page.getByTestId("ticks-used")).toHaveText("8");
  await expect(turning).toHaveAttribute("data-ticks", "8");
  await expect(page.getByTestId("seconds-used")).toHaveText("0.13");
  await expect(page.getByTestId("burst-banks")).toHaveText("1.37");

  // The direction of a walk shows where that led.
  const [startX, , startZ] = await position(page);
  await holdUntil(page, "w", 60);
  await waitForFrames(page, 5);
  const [x, , z] = await position(page);
  const degrees = (Math.atan2(x - startX, startZ - z) * 180) / Math.PI;
  expect(Math.abs(degrees - 96)).toBeLessThan(0.3);
});

test("the tuning panel applies, refuses and resets", async ({ page }) => {
  const field = (name: string) => page.locator(`input[name="${name}"]`);
  const status = page.getByTestId("tuning-status");
  await holdUntil(page, "w", 10);
  await waitForFrames(page, 2);
  const used = await ticksUsed(page);

  await page.keyboard.press("Backquote");
  const movement = page.locator("fieldset", { hasText: "Movement" });
  await expect(movement.locator('input[name="sim.burst_factor"]')).toHaveValue(
    "1.5",
  );
  await field("sim.move_speed").fill("-1");
  await page.getByTestId("tuning-apply").click();
  await expect(status).toHaveText("bad_config");
  await field("sim.move_speed").fill("10.5");
  await field("presentation.playback_speed").fill("0");
  await page.getByTestId("tuning-apply").click();
  await expect(status).toHaveText("bad_presentation: playback_speed");
  await field("presentation.playback_speed").fill("1");
  const dummies = await field("dummies").inputValue();
  await field("dummies").fill("still, ogre");
  await page.getByTestId("tuning-apply").click();
  await expect(status).toHaveText("bad_dummy: ogre");
  // More than the map has spawns for.
  await field("dummies").fill(Array(20).fill("still").join());
  await page.getByTestId("tuning-apply").click();
  await expect(status).toHaveText("bad_player_count");
  expect(await ticksUsed(page)).toBe(used);

  await field("dummies").fill(dummies);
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
  await expect(page.getByTestId("ticks-per-slice")).toHaveText(
    String(SLICE_TICKS),
  );
  await page.keyboard.press("Backquote");
  await expect(page.getByTestId("tuning-panel")).toBeHidden();
});

test("screenshots", async ({ page }, testInfo) => {
  const shoot = (name: string) =>
    page.screenshot({
      path: `test-results/sandbox-${name}-${testInfo.project.name}.png`,
    });
  await holdUntil(page, "w", 15);
  // Turns round to look back along the path.
  await look(page, 170, 25);
  await waitForFrames(page, 5);
  await shoot("planning");
  await page.keyboard.press("h");
  await expect(page.getByTestId("help")).toBeVisible();
  await shoot("keys");
  await page.keyboard.press("h");
  await page.keyboard.press("Backquote");
  await expect(page.getByTestId("tuning-panel")).toBeVisible();
  await shoot("tuning");
});

// Dummy 2 stands 14 m straight ahead of the user, whose eye is 0.7 m above the
// middle of its body.
const WATCHED = '[data-testid="dummy"][data-player="2"]';
const DEGREES_DOWN_TO_DUMMY = 2.86;

async function getTuning(page: Page) {
  const response = await page.request.get("/api/sandbox");
  return (await response.json()).tuning;
}

/** Starts over with some constants changed, as the tuning panel would. */
async function retune(page: Page, edits: object): Promise<void> {
  await page.evaluate((json) => {
    localStorage.setItem("fps_game.sandbox.tuning", json);
  }, JSON.stringify(edits));
  await page.reload();
  await expectPhase(page, "PLANNING");
}

/** Puts the smallest zone on dummy 2. */
async function zoneDummy(page: Page): Promise<void> {
  await look(page, 0, DEGREES_DOWN_TO_DUMMY);
  await placeZone(page);
}

/** Turns the wheel until the zone has this radius. */
async function resizeTo(page: Page, radius: string, direction: "up" | "down") {
  const text = new RegExp(`^${radius.replace(".", "\\.")}`);
  await wheelTo(page, "zone-radius", text, direction);
}

test("a zoned dummy loses health, dies and respawns", async ({ page }) => {
  await retune(page, { presentation: { playback_speed: 0.2 } });
  const dummy = page.locator(WATCHED);
  const health = async () => Number(await dummy.getAttribute("data-health"));
  const fullHealth = await health();
  await expect(page.getByTestId("frags")).toHaveText("0");
  await zoneDummy(page);

  for (let slice = 0; slice < 4; slice++) {
    const action = seeFrame(page, { [PHASE]: "ACTION" });
    await page.keyboard.press("Enter");
    await action;
    await expect.poll(health).toBeLessThan(fullHealth);
    await expect(page.getByTestId("events")).toContainText("hit dummy 2");
    await expectPhase(page, "PLANNING");
    // The zone holds for the next one.
    if ((await page.getByTestId("frags").textContent()) === "1") break;
  }
  await expect(page.getByTestId("frags")).toHaveText("1");
  await expect(page.getByTestId("events")).toContainText("killed dummy 2");
  await expect(dummy).toHaveAttribute("data-alive", "true");
  expect(await health()).toBe(fullHealth);
});

test("the plan goes on under a zone, which a click moves", async ({
  page,
}, testInfo) => {
  const shoot = async (name: string) => {
    await waitForFrames(page, 5);
    await page.screenshot({
      path: `test-results/sandbox-zone-${name}-${testInfo.project.name}.png`,
    });
  };
  const { sim } = await getTuning(page);
  const status = page.getByTestId("zone-status");
  const speed = page.getByTestId("walk-speed");
  const segments = page.getByTestId("timeline-segment");
  const metresPerSecond = (value: number) => `${value.toFixed(1)} m/s`;
  const slowed = sim.move_speed * sim.watch_move_factor;
  // Nobody in the way.
  await retune(page, { dummies: [], presentation: { playback_speed: 0.1 } });
  await expect(status).toHaveText("not placed");
  await expect(page.getByTestId("zone-next")).toHaveText(
    /^Click: 0\.50 m, \d+ m away$/,
  );
  await expect(speed).toHaveText(`Walk: ${metresPerSecond(sim.move_speed)}`);
  await tapFor(page, "KeyW", 30);
  await shoot("before");

  await placeZone(page);
  await expect(speed).toHaveText(`Walk at 50%: ${metresPerSecond(slowed)}`);
  await waitForFrames(page, 5);
  const [, , placedZ] = await position(page);
  await tapFor(page, "KeyW", 20);
  await waitForFrames(page, 5);
  const [, , slowZ] = await position(page);
  expect(placedZ - slowZ).toBeCloseTo((20 * slowed) / sim.tick_rate, 1);
  await expect(page.getByTestId("seconds-for-zone")).toHaveText(
    "1.00 s zone up",
  );
  const shown = () =>
    segments.evaluateAll((elements) =>
      elements.map((element) => {
        const { kind, ticks, watched } = (element as HTMLElement).dataset;
        return [kind, Number(ticks), watched === "true"];
      }),
    );
  expect(await shown()).toEqual([
    ["moving", 30, false],
    ["moving", 20, true],
    ["unspent", 40, true],
  ]);
  await expect(page.getByTestId("burst-banks")).toHaveText("0.00");
  await shoot("walking");

  await placeZone(page);
  await expect(page.getByTestId("seconds-for-zone")).toHaveText(
    "0.67 s zone up",
  );
  expect(await shown()).toEqual([
    ["moving", 50, false],
    ["unspent", 40, true],
  ]);
  await shoot("moved");
  await takeBackZone(page);
  await placeZone(page);

  const walking = seeFrame(page, {
    [PHASE]: "ACTION",
    '[data-testid="zone-status"]': "not placed",
  });
  const watching = seeFrame(page, {
    [PHASE]: "ACTION",
    '[data-testid="zone-status"]': "live",
  });
  await page.keyboard.press("Enter");
  await walking;
  await watching;
  await expectPhase(page, "PLANNING");
});

test("a zone holds until a right click drops it", async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 960, height: 540 });
  await retune(page, { dummies: [], presentation: { playback_speed: 2 } });
  const status = page.getByTestId("zone-status");
  const playOut = async (slice: number) => {
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("slice-index")).toHaveText(
      String(slice + 1),
      { timeout: PHASE_TIMEOUT_MS },
    );
    await expectPhase(page, "PLANNING");
  };
  await zoneDummy(page);
  await resizeTo(page, "1.00 m", "up");
  await playOut(0);
  await expect(status).toHaveText("holds");
  await expect(page.getByText("Right click drops it")).toBeVisible();
  await expect(page.getByTestId("walk-speed")).toContainText("at 50%");
  await expect(page.getByTestId("burst-banks")).toHaveText("0.00");
  await expectNoOverlaps(page);
  await page.screenshot({
    path: `test-results/sandbox-zone-holds-${testInfo.project.name}.png`,
  });
  // Walking does not drop it.
  await tapFor(page, "KeyW", 5);
  await playOut(1);
  await expect(status).toHaveText("holds");
  await expect(page.getByTestId("zone-radius")).toHaveText(/^1\.00 m/);

  await tapFor(page, "KeyW", 5);
  await takeBackZone(page);
  await expect(page.getByTestId("burst-banks")).toHaveText("1.42");
  // Another one takes that back.
  await page.mouse.down({ button: "right" });
  await page.mouse.up({ button: "right" });
  await expect(status).toHaveText("holds");
  await takeBackZone(page);
  await playOut(2);
  await expect(status).toHaveText("not placed");
});

test("a zone can be placed in the sky", async ({ page }, testInfo) => {
  await look(page, 0, -50);
  await placeZone(page);
  await waitForFrames(page, 5);
  await page.screenshot({
    path: `test-results/sandbox-zone-sky-${testInfo.project.name}.png`,
  });
});

test("the name of a player is hidden with the player", async ({
  page,
}, testInfo) => {
  const view = page.getByTestId("view");
  await expect(view).toHaveAttribute("data-named", /\b2\b/);
  // A wall a little higher than dummy 2 and right in front of it, over which the name
  // would stand out.
  await page.route(/\/maps\/arena01/, async (route) => {
    const response = await route.fetch();
    const map = await response.json();
    map.boxes.push({ center: [-16, 0.95, 3], half: [1.5, 0.95, 0.1] });
    await route.fulfill({ response, json: map });
  });
  await page.reload();
  await expectPhase(page, "PLANNING");
  await waitForFrames(page, 5);
  await expect(view).toHaveAttribute("data-named", /\b4\b/);
  await expect(view).not.toHaveAttribute("data-named", /\b2\b/);
  await page.screenshot({
    path: `test-results/sandbox-name-hidden-${testInfo.project.name}.png`,
  });
});

const SLOW_SHOTS = {
  sim: {
    aim_base_ticks: 20,
    aim_zone_radius_ticks: 0,
    aim_off_centre_ticks: 0,
    aim_commit_ticks: 0,
    aim_distance_ticks: 0,
    fire_interval_ticks: 6,
  },
  presentation: { playback_speed: 0.06 },
};

test("the meter fills while a zone aims, and is full when it fires", async ({
  page,
}, testInfo) => {
  const shoot = (name: string) =>
    page.screenshot({
      path: `test-results/sandbox-meter-${name}-${testInfo.project.name}.png`,
    });
  await retune(page, SLOW_SHOTS);
  await zoneDummy(page);
  await resizeTo(page, "1.00 m", "up");

  /** Waits for a frame of the playback in which the meter is in this range. */
  const meterIn = (from: number, to: number, status: string) =>
    page.waitForFunction(
      ([from, to, status]) => {
        const text = (id: string) =>
          document.querySelector(`[data-testid="${id}"]`)?.textContent;
        const canvas = document.querySelector("canvas");
        const meter = canvas?.dataset.aimMeter;
        const share = meter ? Number(meter) : -1;
        return (
          text("phase") === "ACTION" &&
          text("zone-status") === status &&
          share >= from &&
          share <= to && {
            share,
            hasFired: Number(text("bullet-count")) > 0,
          }
        );
      },
      [from, to, status] as const,
      { timeout: PHASE_TIMEOUT_MS },
    );
  const early = meterIn(0.05, 0.5, "aiming");
  const late = meterIn(0.55, 0.95, "aiming");
  const full = meterIn(1, 1, "locked");
  await page.keyboard.press("Enter");
  expect(await (await early).jsonValue()).toMatchObject({ hasFired: false });
  expect(await (await late).jsonValue()).toMatchObject({ hasFired: false });
  await shoot("aiming");
  // The first shot leaves in the tick that fills it.
  expect(await (await full).jsonValue()).toMatchObject({ hasFired: true });
  await shoot("firing");
  // Nothing is left to aim at once the dummy is dead.
  await expect(page.locator(WATCHED)).toHaveAttribute("data-alive", "false");
  await expect(page.getByTestId("zone-status")).toHaveText("live");
  expect(await aimMeter(page)).toBeNull();
});

test("while planning, a smaller zone takes less time to aim", async ({
  page,
}, testInfo) => {
  const shoot = (name: string) =>
    page.screenshot({
      path: `test-results/sandbox-aim-time-${name}-${testInfo.project.name}.png`,
    });
  const { sim } = await getTuning(page);
  const metres = (radius: number) => `${radius.toFixed(2)} m`;
  const time = page.getByTestId("zone-aim");
  expect(await aimMeter(page)).toBeNull();

  await zoneDummy(page);
  await expect(page.getByTestId("zone-radius")).toContainText(
    metres(sim.zone_min_radius),
  );
  /** The ticks that it takes, standing and walking. */
  const ticks = async () => {
    const text = (await time.textContent()) ?? "";
    const [, ...seconds] = /^Aims (.*) s, walking (.*) s$/.exec(text) ?? [];
    return seconds.map((value) => Math.round(Number(value) * sim.tick_rate));
  };
  const [least, walking] = await ticks();
  expect(walking).toBeGreaterThan(least);
  const shortest = (await aimMeter(page)) ?? 0;
  await shoot("smallest");
  await resizeTo(page, metres(sim.zone_max_radius), "up");
  const [most] = await ticks();
  expect(most).toBe(least + sim.aim_zone_radius_ticks);
  const longest = (await aimMeter(page)) ?? 0;
  await shoot("largest");
  expect(shortest).toBeGreaterThan(0);
  expect(longest).toBeGreaterThan(shortest);
  expect(longest).toBeLessThan(1);
  expect(longest / shortest).toBeCloseTo(most / least, 1);
  await resizeTo(page, metres(sim.zone_min_radius), "down");
  expect(await aimMeter(page)).toBe(shortest);
});

test("a replay is watched from the own eyes, and ends at the first key", async ({
  page,
}, testInfo) => {
  // Long enough to see it however slow the frames are.
  await retune(page, { presentation: { playback_speed: 0.1 } });
  await look(page, 0, DEGREES_DOWN_TO_DUMMY);
  await tapFor(page, "KeyD", 5);
  await placeZone(page);
  // To reach the dummy, which is no longer straight ahead.
  await resizeTo(page, "2.00 m", "up");
  await page.keyboard.press("Enter");
  await expectPhase(page, "ACTION");
  await expect(page.getByTestId("slice-index")).toHaveText("1", {
    timeout: 2 * PHASE_TIMEOUT_MS,
  });
  await expectPhase(page, "PLANNING");

  await look(page, 90, 0);
  await tapFor(page, "KeyW", 10);
  await waitForFrames(page, 5);
  const used = await ticksUsed(page);
  const planned = await position(page);
  const view = await viewOf(page);

  await page.keyboard.press("v");
  await expectPhase(page, "REPLAY");
  await expect(page.getByTestId("slice-index")).toHaveText("0");
  await expect(page.getByTestId("events")).toContainText("hit dummy 2");
  await page.screenshot({
    path: `test-results/sandbox-replay-${testInfo.project.name}.png`,
  });
  expect(viewsApart(await viewOf(page), view)).toBeGreaterThan(60);

  await page.keyboard.press("w");
  await expectPhase(page, "PLANNING");
  await expect(page.getByTestId("slice-index")).toHaveText("1");
  await waitForFrames(page, 5);
  expect(await ticksUsed(page)).toBe(used);
  expect(await position(page)).toEqual(planned);
  expect(await viewOf(page)).toEqual(view);
});

test("the trail of a dummy that is shot ends in a cross", async ({
  page,
}, testInfo) => {
  await retune(page, {
    // It would be out of the zone before a slower aim is done.
    sim: { bullet_damage: 100, aim_zone_radius_ticks: 0, aim_distance_ticks: 0 },
    dummies: ["still", "strafe"],
  });
  await zoneDummy(page);
  await resizeTo(page, "2.00 m", "up");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("events")).toContainText("killed dummy 2");
  await expectPhase(page, "PLANNING");
  const [trail, ...others] = await drawnTrails(page);
  // Dummy 1 stands still, which hides it.
  expect(others).toEqual([]);
  expect(trail).toMatchObject({ player: 2, died: true });
  const metres = between(trail.start, trail.end);
  expect(metres).toBeGreaterThan(0.5);
  expect(metres).toBeLessThan(5);
  await page.screenshot({
    path: `test-results/sandbox-trail-death-${testInfo.project.name}.png`,
  });
});

test("a trail has a gap where a wall was in the way", async ({
  page,
}, testInfo) => {
  // A post halfway to dummy 2, which walks from x = -16 to the wall at -19.6. The
  // post hides the places around x = -18.
  await page.route(/\/maps\/arena01/, async (route) => {
    const response = await route.fetch();
    const map = await response.json();
    map.boxes.push({ center: [-17, 1.5, 9], half: [0.4, 1.5, 0.1] });
    await route.fulfill({ response, json: map });
  });
  await retune(page, { dummies: ["still", "strafe"] });
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("slice-index")).toHaveText("1");
  await expectPhase(page, "PLANNING");
  const trails = await drawnTrails(page);
  // It goes there and back.
  expect(trails).toHaveLength(3);
  const [before, after, back] = trails;
  expect(back.firstTick).toBeGreaterThan(TICK_RATE);
  expect(before).toMatchObject({ player: 2, died: false, firstTick: 0 });
  expect(after).toMatchObject({ player: 2, died: false });
  expect(after.firstTick).toBeGreaterThan(5);
  expect(before.end[0]).toBeGreaterThan(-18);
  expect(after.start[0]).toBeLessThan(-18);
  expect(between(before.end, after.start)).toBeGreaterThan(0.5);
  await page.screenshot({
    path: `test-results/sandbox-trail-gap-${testInfo.project.name}.png`,
  });
});

test("the view is on the target before the first shot, and back after", async ({
  page,
}, testInfo) => {
  const shoot = (name: string) =>
    page.screenshot({
      path: `test-results/sandbox-${name}-${testInfo.project.name}.png`,
    });
  // Slow enough to see a bullet, which is there for two or three ticks, and with
  // times that show each moment for long enough, whatever those of the game are.
  await retune(page, SLOW_SHOTS);
  // Off to the side, with the dummy still in the zone.
  await look(page, 5, DEGREES_DOWN_TO_DUMMY);
  await placeZone(page);
  await resizeTo(page, "4.00 m", "up");
  const planned = await viewOf(page);
  expect(viewsApart(planned, [-5, -DEGREES_DOWN_TO_DUMMY])).toBeLessThan(0.1);

  const plannedText = await page.getByTestId("view").getAttribute("data-view");

  /** Waits for the playback to get to `moment`, and returns the view then. */
  const viewAt = async (moment: "aiming" | "hurt" | "shot" | "back") => {
    const view = await page.waitForFunction(
      ([moment, dummy, planned]) => {
        const part = (selector: string) =>
          document.querySelector(selector) as HTMLElement;
        const { firing, view } = part("canvas").dataset;
        const health = Number(part(dummy).dataset.health);
        const phase = part('[data-testid="phase"]').textContent;
        if (phase !== "ACTION") return null;
        const share = Number.parseFloat(
          part('[data-testid="playhead"]').style.left,
        );
        const status = part('[data-testid="zone-status"]').textContent;
        const bullets = part('[data-testid="bullet-count"]').textContent;
        const isShot = firing === "true" && bullets !== "0";
        const isThere = {
          // The plan looks away by then.
          aiming: status === "aiming" && share > 10,
          hurt: health < 100,
          // With frames that are too slow to have the flash in one, any will do.
          shot: health < 100 && (isShot || health === 0),
          // Dead, with the view where it was planned.
          back: health === 0 && view === planned,
        };
        return isThere[moment] && view;
      },
      [moment, WATCHED, plannedText] as const,
      { timeout: PHASE_TIMEOUT_MS },
    );
    return String(await view.jsonValue())
      .split(" ")
      .map(Number);
  };

  const onDummy = [0, -DEGREES_DOWN_TO_DUMMY];
  const aiming = viewAt("aiming");
  const hurt = viewAt("hurt");
  const shot = viewAt("shot");
  const back = viewAt("back");
  await page.keyboard.press("Enter");
  expect(viewsApart(await aiming, onDummy)).toBeLessThan(0.5);
  await shoot("aiming");
  expect(viewsApart(await hurt, onDummy)).toBeLessThan(0.5);
  await shot;
  await shoot("on-target");
  // Three hits kill, and then there is nothing left to look at.
  await back;
  await expect(page.getByTestId("slice-index")).toHaveText("1", {
    timeout: PHASE_TIMEOUT_MS,
  });
  await expectPhase(page, "PLANNING");
  expect(viewsApart(await viewOf(page), planned)).toBeLessThan(0.1);
});

test("a dummy is shot over cover that hides all but its head", async ({
  page,
}, testInfo) => {
  // One right in front of the user, and one in front of dummy 2. The simulation
  // and the view both load this file.
  await page.route(/\/maps\/arena01/, async (route) => {
    const response = await route.fetch();
    const map = await response.json();
    for (const z of [14.8, 3]) {
      map.boxes.push({ center: [-16, 0.7, z], half: [1.5, 0.7, 0.15] });
    }
    await route.fulfill({ response, json: map });
  });
  await retune(page, SLOW_SHOTS);
  // The dummy is as tall as the user, so its head is straight ahead.
  await placeZone(page);
  const flight = page.waitForFunction(
    () => {
      const canvas = document.querySelector("canvas");
      const bullets = document.querySelector('[data-testid="bullet-count"]');
      return canvas?.dataset.firing === "true" && bullets?.textContent !== "0";
    },
    undefined,
    { timeout: PHASE_TIMEOUT_MS },
  );
  await page.keyboard.press("Enter");
  await flight;
  await page.screenshot({
    path: `test-results/sandbox-over-cover-${testInfo.project.name}.png`,
  });
  await expect(page.getByTestId("events")).toContainText("dummy 2");
});

test("combat screenshots", async ({ page }, testInfo) => {
  const shoot = (name: string) =>
    page.screenshot({
      path: `test-results/sandbox-${name}-${testInfo.project.name}.png`,
    });
  const bullets = async () =>
    Number(await page.getByTestId("bullet-count").textContent());

  // Slow bullets that do not kill, so that the slice ends with some in the air.
  await retune(page, {
    sim: { bullet_speed: 60, bullet_damage: 10, fire_interval_ticks: 6 },
    presentation: { playback_speed: 0.1 },
    dummies: ["jump", "still", "still", "strafe"],
  });
  await zoneDummy(page);
  await resizeTo(page, "1.50 m", "up");
  await waitForFrames(page, 5);
  await shoot("zone");

  await page.keyboard.press("Enter");
  await expect(page.locator(WATCHED)).not.toHaveAttribute("data-health", "100");
  await expect.poll(bullets).toBeGreaterThan(1);
  await shoot("playback");

  await expectPhase(page, "PLANNING");
  const frozen = await bullets();
  expect(frozen).toBeGreaterThan(0);
  await look(page, 30, 0);
  await waitForFrames(page, 30);
  expect(await bullets()).toBe(frozen);
  await shoot("frozen");
});

// Rolls on to 3 m behind dummy 2 if thrown from the first spawn.
const DEGREES_UP_TO_THROW = 0;

test("a thrown grenade hurts a dummy one slice later", async ({ page }) => {
  await retune(page, { presentation: { playback_speed: 2 } });
  const status = page.getByTestId("grenade-status");
  const live = page.getByTestId("live-grenade");
  const events = page.getByTestId("events");
  await expect(status).toHaveText("ready");
  await armThrow(page, DEGREES_UP_TO_THROW);
  await makeThrow(page);
  await expect(page.getByTestId("ticks-used")).toHaveText("1");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("slice-index")).toHaveText("1", {
    timeout: PHASE_TIMEOUT_MS,
  });
  await expectPhase(page, "PLANNING");
  await expect(live).toHaveCount(1);
  await expect(live).toContainText("Your grenade: 0.8 s");
  await expect(events).not.toContainText("grenade");

  await expect(status).toHaveText("ready in 2 slices");
  await page.keyboard.press("g");
  await expect(page.getByTestId("zone-notice")).toHaveText(
    "Your next grenade is not ready yet",
  );
  expect((await drawnArc(page)).points).toBe(0);

  await page.keyboard.press("Enter");
  await expect(events).toContainText(/dummy 2 with a grenade/, {
    timeout: PHASE_TIMEOUT_MS,
  });
  await expectPhase(page, "PLANNING");
  await expect(live).toHaveCount(0);
  await expect(status).toHaveText("ready in 1 slice");
  const health = Number(
    await page.locator(WATCHED).getAttribute("data-health"),
  );
  expect(health).toBeLessThan((await getTuning(page)).sim.player_health);
});

/** Metres across the ground, as the HUD says it. */
async function throwDistance(page: Page): Promise<number> {
  const text = await page.getByTestId("grenade-distance").textContent();
  expect(text).toMatch(/^\d+\.\d m$/);
  return Number.parseFloat(text ?? "");
}

/** Where on the screen a throw ends, in pixels. */
async function landingMark(page: Page): Promise<number[]> {
  const text = await page.getByTestId("view").getAttribute("data-arc-mark");
  return (text ?? "").split(" ").map(Number);
}

test("the drawn arc follows the view, as far as a throw goes", async ({
  page,
}, testInfo) => {
  const distance = page.getByTestId("grenade-distance");
  // East, where nothing is in the way for 30 m.
  await look(page, 90, 0);
  expect((await drawnArc(page)).points).toBe(0);
  await armThrow(page, 0);
  const lengths: number[] = [];
  // The last one flies the furthest, with the horizon still in view.
  for (const up of [0, 6, 6, 5]) {
    await look(page, 0, -up);
    const { start, end, points } = await drawnArc(page);
    expect(points).toBe(FUSE_TICKS);
    expect(end[2]).toBeCloseTo(16, 0);
    const metres = end[0] - start[0];
    // The arc is drawn from the hand, which is less than half a metre away.
    expect(Math.abs((await throwDistance(page)) - metres)).toBeLessThan(0.5);
    lengths.push(metres);
  }
  const [level, low, high, furthest] = lengths;
  expect(low).toBeGreaterThan(level + 1);
  expect(high).toBeGreaterThan(low + 1);
  expect(furthest).toBeGreaterThan(28);
  // It ends on the screen, above the panel at the bottom.
  const [, markY] = await landingMark(page);
  const budget = await page.getByTestId("hud-budget").boundingBox();
  expect(markY).toBeGreaterThan(360);
  expect(markY).toBeLessThan(budget?.y ?? 0);
  await page.screenshot({
    path: `test-results/sandbox-arc-far-${testInfo.project.name}.png`,
  });
  // The throw is still armed, so this takes it back.
  await page.keyboard.press("g");
  await expect(page.getByTestId("grenade-status")).toHaveText("ready");

  for (const takeBack of [
    () => page.keyboard.press("g"),
    async () => {
      await page.mouse.down({ button: "right" });
      await page.mouse.up({ button: "right" });
    },
    () => page.keyboard.press("r"),
  ]) {
    for (const isMade of [false, true]) {
      await page.keyboard.press("g");
      await expect(page.getByTestId("grenade-status")).toHaveText("armed");
      if (isMade) await makeThrow(page);
      expect((await drawnArc(page)).points).toBe(FUSE_TICKS);
      await takeBack();
      await expect(page.getByTestId("grenade-status")).toHaveText("ready");
      await expect(distance).toHaveText("");
      expect((await drawnArc(page)).points).toBe(0);
    }
  }
});

test("a throw leaves from where the ghost stood, however it goes on", async ({
  page,
}, testInfo) => {
  const shoot = (name: string) =>
    page.screenshot({
      path: `test-results/sandbox-${name}-${testInfo.project.name}.png`,
    });
  // 3.5 m north, to z = 12.5.
  await tapFor(page, "KeyW", 20);
  await armThrow(page, 5);
  await waitForFrames(page, 5);
  await shoot("arc-armed");
  const armed = await drawnArc(page);
  await makeThrow(page);

  // 3.5 m east, and a look back at where it goes.
  await tapFor(page, "KeyD", 20);
  await look(page, -25, 15);
  await waitForFrames(page, 5);
  expect(between(await position(page), [-12.5, 0, 12.5])).toBeLessThan(0.05);
  const made = await drawnArc(page);
  // One tick after it left the eye, which is 1.6 m up.
  const eye = [-16, 1.6, 12.5];
  expect(between(made.start, eye)).toBeLessThan(0.45);
  expect(made.end).toEqual(armed.end);
  expect(made.points).toBe(FUSE_TICKS);
  await shoot("arc-made");

  await page.keyboard.press("Enter");
  await expect(page.getByTestId("slice-index")).toHaveText("1", {
    timeout: PHASE_TIMEOUT_MS,
  });
  await expectPhase(page, "PLANNING");
  // It left a third of a second into the slice, and has one and a half.
  await expect(page.getByTestId("live-grenade")).toContainText("1.1 s");
});

test("a zone and a throw in one slice both count", async ({ page }) => {
  await retune(page, { presentation: { playback_speed: 2 } });
  const grenade = page.getByTestId("grenade-status");
  const zone = page.getByTestId("zone-status");
  await armThrow(page, 10);
  const armed = await drawnArc(page);
  // The wheel is for the zone, also while a throw is armed.
  await wheelTo(page, "zone-next", /1\.00 m/, "up");
  expect(await drawnArc(page)).toEqual(armed);
  await makeThrow(page);
  await look(page, 0, 10 + DEGREES_DOWN_TO_DUMMY);
  await placeZone(page);
  await resizeTo(page, "1.50 m", "up");
  expect((await drawnArc(page)).end).toEqual(armed.end);
  await expect(zone).toHaveText("live");

  await page.keyboard.press("Enter");
  await expect(page.getByTestId("events")).toContainText("hit dummy 2", {
    timeout: PHASE_TIMEOUT_MS,
  });
  await expect(page.getByTestId("slice-index")).toHaveText("1", {
    timeout: PHASE_TIMEOUT_MS,
  });
  await expectPhase(page, "PLANNING");
  await expect(page.getByTestId("live-grenade")).toHaveCount(1);
  await expect(grenade).toHaveText("ready in 2 slices");
});

test("right click takes back the zone before the throw", async ({ page }) => {
  await armThrow(page, DEGREES_UP_TO_THROW);
  await makeThrow(page);
  await placeZone(page);
  const rightClick = async () => {
    await page.mouse.down({ button: "right" });
    await page.mouse.up({ button: "right" });
  };
  await rightClick();
  await expect(page.getByTestId("zone-status")).toHaveText("not placed");
  await expect(page.getByTestId("grenade-status")).toHaveText("set");
  await rightClick();
  await expect(page.getByTestId("grenade-status")).toHaveText("ready");
});

test("H shows and hides the keys", async ({ page }) => {
  const help = page.getByTestId("help");
  await expect(help).toBeHidden();
  await expect(page.getByTestId("help-hint")).toBeVisible();
  await page.keyboard.press("h");
  await expect(help).toBeVisible();
  await expect(help).toContainText("Tuning panel");
  await page.keyboard.press("h");
  await expect(help).toBeHidden();
});

for (const [width, height] of [
  [960, 540],
  [1280, 720],
]) {
  test(`nothing overlaps in the HUD at ${width} by ${height}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await armThrow(page, DEGREES_UP_TO_THROW);
    await expectNoOverlaps(page);
    await page.keyboard.press("h");
    await expect(page.getByTestId("help")).toBeVisible();
    await expectNoOverlaps(page);
  });
}

test("a slice of standing still makes for a burst", async ({
  page,
}, testInfo) => {
  // Nobody in the way.
  await retune(page, { dummies: [], presentation: { playback_speed: 2 } });
  const left = page.getByTestId("burst-left");
  const banks = page.getByTestId("burst-banks");
  const spent = page.locator(
    '[data-testid="timeline-segment"][data-kind="moving"][data-burst="true"]',
  );
  await expect(left).toHaveText("0.00");
  await expect(banks).toHaveText("1.50");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("slice-index")).toHaveText("1", {
    timeout: PHASE_TIMEOUT_MS,
  });
  await expectPhase(page, "PLANNING");
  await expect(left).toHaveText("1.50");

  const [startX, , startZ] = await position(page);
  await holdUntil(page, "d", 20);
  await waitForFrames(page, 5);
  const used = await ticksUsed(page);
  await expect(spent).toHaveAttribute("data-ticks", String(used));
  const rest = ((SLICE_TICKS - used) / TICK_RATE).toFixed(2);
  await expect(left).toHaveText(rest);
  await expect(banks).toHaveText(rest);
  await page.screenshot({
    path: `test-results/sandbox-burst-${testInfo.project.name}.png`,
  });

  await holdUntil(page, "d", SLICE_TICKS);
  await waitForFrames(page, 5);
  // 15.75 m without the burst, and half of that more with it.
  const [x, , z] = await position(page);
  expect(Math.abs(x - startX - 23.625)).toBeLessThan(0.1);
  expect(z).toBeCloseTo(startZ, 1);
  await expect(left).toHaveText("0.00");
  await expect(banks).toHaveText("0.00");

  // The simulation agrees, and the time is spent.
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("slice-index")).toHaveText("2", {
    timeout: PHASE_TIMEOUT_MS,
  });
  await expectPhase(page, "PLANNING");
  expect(Math.abs((await position(page))[0] - x)).toBeLessThan(0.02);
  await expect(left).toHaveText("0.00");
});

test("grenade screenshots", async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  const shoot = (name: string) =>
    page.screenshot({
      path: `test-results/sandbox-${name}-${testInfo.project.name}.png`,
    });
  // Slow enough to catch the blast.
  await retune(page, { presentation: { playback_speed: 0.2 } });
  await armThrow(page, DEGREES_UP_TO_THROW);
  await makeThrow(page);
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("slice-index")).toHaveText("1", {
    timeout: 2 * PHASE_TIMEOUT_MS,
  });
  await expect(page.getByTestId("live-grenade")).toHaveCount(1);
  await waitForFrames(page, 5);
  await shoot("grenade");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("events")).toContainText("with a grenade", {
    timeout: 2 * PHASE_TIMEOUT_MS,
  });
  await shoot("blast");
});

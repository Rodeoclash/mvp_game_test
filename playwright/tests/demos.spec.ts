import { readFile } from "node:fs/promises";
import { expect } from "@playwright/test";
import { PHASE_TIMEOUT_MS } from "./helpers";
import { addBot, startMatch, test } from "./players";

test("the demos are not for everyone", async ({ request }) => {
  const listed = await request.get("/demos");
  expect(listed.status()).toBe(401);
  const demo = await request.get("/demos/anything");
  expect(demo.status()).toBe(401);
});

test.describe("after a match", () => {
  test.use({ isQuick: true, level: "office01" });
  test.describe.configure({ timeout: 240_000 });

  test("its demo can be downloaded", async ({ lobbyOf, browser, baseURL }) => {
    const [ann] = await lobbyOf("Ann");
    const room = new URL(ann.url()).pathname.split("/").at(-1);
    await addBot(ann, "human");
    await startMatch([ann]);
    await expect(ann.getByTestId("room-result")).toBeVisible({
      // The match takes a minute, and its last slice up to 17 seconds more.
      timeout: 5 * PHASE_TIMEOUT_MS,
    });

    // The password is that of docker-compose.e2e.yml.
    const context = await browser.newContext({
      baseURL,
      httpCredentials: { username: "anyone", password: "e2e-only" },
    });
    const page = await context.newPage();
    await page.goto("/demos");
    const row = page.locator(`[data-testid="demo"][data-demo="${room}-1"]`);
    await expect(row.getByTestId("demo-map")).toHaveText("office01");
    await expect(row.getByTestId("demo-players")).toHaveText(
      /^Human -?\d+, Bot Human -?\d+$/,
    );
    // The build is that of docker-compose.e2e.yml, and is the one that runs.
    await expect(row.getByTestId("demo-build")).toHaveText("e2e0000");
    await expect(row.getByTestId("demo-build-note")).toHaveCount(0);
    const slices = Number(await row.getByTestId("demo-slices").textContent());
    expect(slices).toBeGreaterThan(0);

    const downloading = page.waitForEvent("download");
    await row.getByTestId("demo-download").click();
    const download = await downloading;
    expect(download.suggestedFilename()).toBe(`${room}-1.json`);
    const demo = JSON.parse(await readFile(await download.path(), "utf8"));
    expect(demo).toMatchObject({
      version: 2,
      build: "e2e0000000000000000000000000000000000000",
      id: `${room}-1`,
      map: "office01",
      players: [
        { slot: 0, kind: "human", style: null },
        { slot: 1, kind: "bot", style: "human" },
      ],
    });
    expect(demo.slices).toHaveLength(slices);
    for (const { plans, hash } of demo.slices) {
      expect(plans).toHaveLength(2);
      expect(hash).toMatch(/^[0-9a-f]{16}$/);
    }
    await context.close();
  });
});

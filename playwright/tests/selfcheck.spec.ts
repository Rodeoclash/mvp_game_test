import { expect, test } from "@playwright/test";

const RESULT_TIMEOUT_MS = 30_000;

test("this browser computes the server's hashes", async ({ page, request }) => {
  const problems: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") problems.push(message.text());
  });
  page.on("pageerror", (error) => problems.push(error.message));
  page.on("requestfailed", (failed) => {
    problems.push(`${failed.url()}: ${failed.failure()?.errorText}`);
  });
  page.on("response", (response) => {
    if (!response.ok())
      problems.push(`${response.url()}: ${response.status()}`);
  });

  await page.goto("/selfcheck");
  await expect(page.getByTestId("selfcheck-result")).toHaveText("PASS", {
    timeout: RESULT_TIMEOUT_MS,
  });

  const { scenarios } = await (await request.get("/api/selfcheck")).json();
  expect(scenarios).toHaveLength(10);
  await expect(
    page.locator("[data-testid=selfcheck-scenario][data-status=pass]"),
  ).toHaveCount(scenarios.length);
  expect(problems).toEqual([]);
});

test("a hash that differs from the server's fails its scenario", async ({
  page,
}) => {
  await page.route("**/api/selfcheck", async (route) => {
    // route.fetch() cannot decode zstd, which the server picks when offered.
    const response = await route.fetch({
      headers: { ...route.request().headers(), "accept-encoding": "identity" },
    });
    const body = await response.json();
    const slice = body.scenarios[0].slices[0];
    slice.hash = (slice.hash[0] === "0" ? "1" : "0") + slice.hash.slice(1);
    await route.fulfill({ response, json: body });
  });

  await page.goto("/selfcheck");
  await expect(page.getByTestId("selfcheck-result")).toHaveText("FAIL", {
    timeout: RESULT_TIMEOUT_MS,
  });
  await expect(
    page.locator("[data-testid=selfcheck-scenario][data-status=fail]"),
  ).toHaveCount(1);
});

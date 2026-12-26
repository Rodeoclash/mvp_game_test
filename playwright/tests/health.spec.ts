import { expect, test } from "@playwright/test";

test("the liveness endpoint answers ok", async ({ request }) => {
  const response = await request.get("/health/live");
  expect(response.status()).toBe(200);
  expect(await response.text()).toBe("ok");
});

test("robots.txt disallows everything", async ({ request }) => {
  const response = await request.get("/robots.txt");
  expect(response.status()).toBe(200);
  expect(await response.text()).toContain("Disallow: /");
});

test("pages ask not to be indexed", async ({ page }) => {
  const response = await page.goto("/selfcheck");
  expect(response?.status()).toBe(200);
  expect(response?.headers()["x-robots-tag"]).toBe("noindex");
});

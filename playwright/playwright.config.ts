import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  testDir: "./tests",
  fullyParallel: true,
  forbidOnly: true,
  retries: 0,
  use: {
    baseURL: process.env.BASE_URL ?? "http://localhost:4000",
  },
  projects: [
    { name: "chromium", use: { ...devices["Desktop Chrome"] } },
    // Headless Firefox has no WebGL without a GPU, so this one needs a display.
    // It stops drawing windows that are covered, so only one test runs at a
    // time. Tests with several players give each a display, see players.ts.
    {
      name: "firefox",
      use: { ...devices["Desktop Firefox"], headless: false },
      workers: 1,
    },
    { name: "webkit", use: { ...devices["Desktop Safari"] } },
  ],
});

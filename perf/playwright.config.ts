import { defineConfig } from "@playwright/test"

/**
 * Performance suite. Every interaction has a time budget; going over fails the test.
 *
 *   pnpm test              budgets for a typical dev machine
 *   pnpm test:throttled    4x CPU slowdown with budgets scaled to match (a slow laptop)
 *
 * A hub is started on PERF_PORT (default 7431) from ../target/release/gm, so build it first:
 *   (cd web && pnpm build) && cargo build --release
 */
export default defineConfig({
  testDir: "tests",
  // Timing tests must not compete with each other for CPU.
  workers: 1,
  fullyParallel: false,
  retries: 0,
  timeout: 60_000,
  reporter: [["list"], ["html", { open: "never" }]],
  globalSetup: "./tests/global-setup.ts",
  globalTeardown: "./tests/global-teardown.ts",
  use: {
    channel: "chrome",
    viewport: { width: 1440, height: 900 },
    trace: "retain-on-failure",
  },
  projects: [
    { name: "api", testMatch: /api\.perf\.ts/ },
    { name: "hub-gui", testMatch: /gui\.perf\.ts/ },
    { name: "site", testMatch: /site\.perf\.ts/ },
    { name: "desktop", testMatch: /desktop\.perf\.ts/ },
  ],
})

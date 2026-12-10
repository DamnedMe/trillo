import { defineConfig, devices } from '@playwright/test';

// The tests drive the built web app as the Trillo server serves it: start
// the server first (see tests/README.md).
export default defineConfig({
  testDir: 'tests',
  timeout: 120_000,
  workers: 1,
  reporter: 'list',
  use: {
    baseURL: process.env.TRILLO_TEST_SERVER ?? 'http://127.0.0.1:8787',
    trace: 'off',
  },
  projects: [
    {
      name: 'chromium',
      use: {
        ...devices['Pixel 7'],
        // A Chromium already on the machine, when Playwright's own is not installed.
        launchOptions: { executablePath: process.env.TRILLO_CHROMIUM || undefined },
      },
    },
    // Not an iPhone, but the same browser engine family: run on request
    // (`npx playwright test --project=webkit`).
    { name: 'webkit', use: { ...devices['iPhone 15'] } },
  ],
});

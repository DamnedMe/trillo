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
      testIgnore: /safari\.spec\.ts/,
      use: {
        ...devices['Pixel 7'],
        // The whole browser, not the "headless shell" Playwright starts by
        // default: the shell has no notifications, and the tests of the
        // phone's notifications would find them unsupported.
        channel: process.env.TRILLO_CHROMIUM ? undefined : 'chromium',
        // A Chromium already on the machine, when Playwright's own is not installed.
        launchOptions: {
          executablePath: process.env.TRILLO_CHROMIUM || undefined,
          // A microphone that hums by itself and asks nobody, for the voice messages.
          args: ['--use-fake-ui-for-media-stream', '--use-fake-device-for-media-stream'],
        },
      },
    },
    // Not an iPhone, but the same browser engine family: run on request
    // (`npx playwright test --project=webkit`). The test opens WebKit
    // itself, with a profile that stays (see tests/safari.spec.ts).
    { name: 'webkit', testMatch: /safari\.spec\.ts/ },
  ],
});

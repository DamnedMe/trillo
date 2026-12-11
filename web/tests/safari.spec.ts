import { devices, test, webkit } from '@playwright/test';

import { phoneCheck } from './check';

// The closest thing to an iPhone's Safari that runs on Linux. Playwright's
// WebKit normally keeps nothing on disk, as in private browsing, and then
// has no private storage for the archive at all: so this test gives it a
// profile that stays, as Safari has outside private browsing.
test('the phone check passes in WebKit with a profile that stays', async ({ baseURL }, testInfo) => {
  const { defaultBrowserType: _, ...iphone } = devices['iPhone 15'];
  const context = await webkit.launchPersistentContext(testInfo.outputPath('profilo'), { ...iphone, baseURL });
  try {
    await phoneCheck(context.pages()[0] ?? (await context.newPage()));
  } finally {
    await context.close();
  }
});

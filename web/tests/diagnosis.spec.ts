import { test } from '@playwright/test';

import { phoneCheck } from './check';

test('the phone check passes and the archive survives a reload', async ({ page }) => {
  await phoneCheck(page);
});

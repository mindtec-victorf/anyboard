import { test, expect } from '../fixtures.mjs';

const ONE = "() => document.querySelectorAll('aside.side.on, #drawer.on').length";

/**
 * Waits until the page has read the Cloud status once, so the top bar is not drawn again under the test.
 * @param {import('@playwright/test').Page} page
 */
const cloudRead = async (page) => {
  await page.waitForFunction(() => performance.getEntriesByType('resource').some((e) => e.name.endsWith('/api/cloud')));
  await page.waitForTimeout(150);
};

test('opening a side panel closes the open card and leaves its route', async ({ open, page }) => {
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on');
  await page.click('#cloud-gear');
  await page.waitForSelector('#settings.on');
  await page.waitForFunction("() => location.hash === '#/b/checkout'");
  await page.waitForSelector('#drawer:not(.on)', { state: 'attached' });
  expect(await page.evaluate(ONE)).toBe(1);
});

test('only one side panel shows at a time: opening it again or from the indicator reuses it', async ({ open, page }) => {
  await open('#/b/checkout');
  await cloudRead(page);
  await page.click('#cloud-gear');
  await page.waitForSelector('#settings.on');
  await page.click('#cloud-gear');
  await expect(page.locator('#settings.on')).toHaveCount(0);
  await page.click('#cloud-gear');
  await page.waitForSelector('#settings.on');
  await expect(page.locator('aside.side')).toHaveCount(1);
  expect(await page.evaluate(ONE)).toBe(1);
});

test('Escape closes the side panel and gives the focus back to the gear that opened it', async ({ open, page }) => {
  await open('#/b/checkout');
  await cloudRead(page);
  await page.click('#cloud-gear');
  await page.waitForSelector('#settings.on');
  await page.getByRole('tab', { name: 'General' }).click();
  await page.keyboard.press('Escape');
  await expect(page.locator('#settings.on')).toHaveCount(0);
  await page.waitForFunction("() => document.activeElement?.id === 'cloud-gear'");
});

test('opening a card closes the side panel', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('#cloud-gear');
  await page.waitForSelector('#settings.on');
  await page.click('button[aria-label^="#5 "]');
  await page.waitForSelector('#drawer.on');
  await expect(page.locator('#settings.on')).toHaveCount(0);
  expect(await page.evaluate(ONE)).toBe(1);
});

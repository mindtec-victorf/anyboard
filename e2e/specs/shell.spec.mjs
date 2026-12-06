import { test, expect } from '../fixtures.mjs';

test('each route shows its root: home, a board with five columns, a card drawer over its board, and For you', async ({ open, page }) => {
  await open('#/');
  await expect(page.locator('#home')).toBeVisible();
  await open('#/b/checkout');
  await expect(page.locator('#board .col')).toHaveCount(5);
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on');
  await expect(page.locator('#board')).toBeVisible();
  await open('#/for-you');
  await expect(page.locator('#board.foryou')).toBeVisible();
});

test('the page uses the embedded Inter font and names the board in the tab title', async ({ open, page }) => {
  await open('#/b/checkout');
  expect(await page.title()).toContain('Acme Checkout');
  await page.evaluate('document.fonts.ready');
  expect(await page.evaluate("document.fonts.check('14px Inter')")).toBe(true);
});

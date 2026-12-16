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

test('icons of items have no background box; only the section icon (.sec-i) does', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.evaluate(() => {
    const m = document.createElement('div');
    m.innerHTML = '<span class="mi-i"></span><span class="fi-i"></span><span class="lk-i"></span><span class="sec-i"></span>';
    document.body.append(m);
  });
  const bg = (c) => page.evaluate((s) => getComputedStyle(document.querySelector(s)).backgroundColor, c);
  for (const c of ['.mi-i', '.fi-i', '.lk-i']) expect(await bg(c)).toBe('rgba(0, 0, 0, 0)');
  expect(await bg('.sec-i')).not.toBe('rgba(0, 0, 0, 0)');
});

test('the avatar menu, with no Cloud connected, lists only My deadlines', async ({ open, page }) => {
  await open('#/');
  await page.click('#profile');
  await expect(page.locator('#ctx-menu [role=menuitem]')).toHaveText([/^My deadlines/]);
});

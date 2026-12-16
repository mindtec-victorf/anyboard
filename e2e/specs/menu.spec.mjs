import { test, expect } from '../fixtures.mjs';

const ADD = '.col[data-col="todo"] .addv';
const IMPORT = '#ctx-menu.addm .sub > .mi';

/**
 * Returns the centre of the first element matching `sel`, as the page lays it out now.
 * @param {import('@playwright/test').Page} page
 * @param {string} sel
 * @returns {Promise<{ x: number, y: number, box: { x: number, y: number, width: number, height: number } }>}
 */
async function centre(page, sel) {
  const box = await page.locator(sel).first().boundingBox();
  return { x: box.x + box.width / 2, y: box.y + box.height / 2, box };
}

test('a menu opens with no flyout expanded', async ({ open, page }) => {
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on');
  await page.click('#drawer .dbar button.dmenu');
  await expect(page.locator('#ctx-menu .has-sub')).toBeVisible();
  await expect(page.locator('#ctx-menu .fly')).toBeHidden();
});

test('a flyout closes when the pointer goes to another item', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click(ADD);
  await page.hover(IMPORT);
  await expect(page.locator('#ctx-menu .imp')).toBeVisible();
  await page.locator('#ctx-menu.addm .mi', { hasText: 'Link' }).hover();
  await expect(page.locator('#ctx-menu .imp')).toBeHidden({ timeout: 300 });
});

test('the pointer can cross to the flyout diagonally', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.locator('.c[data-id="2"]').click({ button: 'right' });
  const head = page.locator('#ctx-menu.cardm .has-sub', { hasText: 'Move to' });
  await head.hover();
  const fly = '#ctx-menu .sub:has(> .has-sub:text("Move to")) > .fly';
  await expect(page.locator(fly)).toBeVisible();
  const from = await centre(page, '#ctx-menu.cardm .has-sub');
  const to = (await page.locator(fly).boundingBox());
  const [tx, ty] = [to.x + 30, to.y + to.height - 12];
  for (let i = 1; i <= 8; i++) {
    await page.mouse.move(from.x + ((tx - from.x) * i) / 8, from.y + ((ty - from.y) * i) / 8);
    await page.waitForTimeout(40);
  }
  await expect(page.locator(fly)).toBeVisible();
  await expect(page.locator('#ctx-menu .fly:visible')).toHaveCount(1);
});

test('a route change closes an open menu', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click(ADD);
  await page.hover(IMPORT);
  await page.locator('#ctx-menu .ip-q').fill('doc');
  await page.evaluate(() => { location.hash = '#/'; });
  await page.waitForSelector('#home');
  await expect(page.locator('#ctx-menu')).toHaveCount(0);
});

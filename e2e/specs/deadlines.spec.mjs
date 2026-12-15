import { test, expect, cli } from '../fixtures.mjs';

/**
 * Returns the local date `days` from today as YYYY-MM-DD.
 * @param {number} days
 * @returns {string}
 */
function day(days) {
  const d = new Date();
  d.setDate(d.getDate() + days);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

test('the profile menu opens My deadlines, which groups the For you cards by due date and opens a card on its own board', async ({ home, open, page }) => {
  const week = new Date().getDay() !== 0;
  cli(home.env, 'set', '4', '--due', day(-3), '--board', 'checkout');
  cli(home.env, 'set', '5', '--for', 'user', '--due', day(0), '--board', 'checkout');
  cli(home.env, 'set', '6', '--for', 'user', '--due', day(40), '--board', 'checkout');
  cli(home.env, 'set', '7', '--for', 'user', '--due', day(week ? 1 : 40), '--board', 'checkout');
  await open('#/');
  await page.click('#profile');
  const item = page.locator('#ctx-menu').getByRole('menuitem', { name: 'My deadlines' });
  await expect(item).toBeVisible();
  await item.click();
  await page.waitForSelector('#view[data-route="#/deadlines"]');
  await expect(page.locator('#ctx-menu')).toHaveCount(0);
  const panel = page.getByRole('region', { name: 'My deadlines' });
  await expect(panel.locator('.dl-g')).toHaveText(['Late · 1', 'Today · 1', ...(week ? ['This week · 1'] : []), `Later · ${week ? 1 : 2}`]);
  await expect(panel.locator('.dl-r[data-id="checkout:4"] .dl-d.late')).toBeVisible();
  await expect(panel.locator('.dl-r[data-id="checkout:5"] .dl-d.today')).toBeVisible();
  await expect(panel.locator(`.dl-r[data-id="checkout:7"] .dl-d.${week ? 'week' : 'later'}`)).toBeVisible();
  await expect(panel.locator('.dl-r').first()).toHaveAttribute('data-id', 'checkout:4');
  await expect(panel.locator('.dl-r[data-id="checkout:5"]')).toContainText('Acme Checkout');
  await panel.locator('.dl-r[data-id="checkout:5"]').click();
  await page.waitForSelector('#view[data-route="#/b/checkout/c/5"]');
  await page.waitForSelector('#drawer.on');
  await expect(page.locator('#board')).toBeVisible();
});

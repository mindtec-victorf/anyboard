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

/**
 * Gives cards 4 (for nobody), 5, 6 and 7 of checkout due dates 3 days ago, today, in 40 days and tomorrow, and returns whether tomorrow is still this week.
 * @param {Record<string, string>} env
 * @returns {boolean}
 */
function seed(env) {
  cli(env, 'set', '4', '--due', day(-3), '--board', 'checkout');
  cli(env, 'set', '5', '--for', 'user', '--due', day(0), '--board', 'checkout');
  cli(env, 'set', '6', '--for', 'user', '--due', day(40), '--board', 'checkout');
  cli(env, 'set', '7', '--due', day(1), '--board', 'checkout');
  return new Date().getDay() !== 0;
}

test('the My deadlines tile sits beside For you and opens #/prazos, which groups every card with a due date and opens a card on its own board', async ({ home, open, page }) => {
  const week = seed(home.env);
  await open('#/');
  const tiles = page.locator('.tiles').first().locator('.tile');
  await expect(tiles).toHaveCount(2);
  await expect(tiles.nth(1)).toHaveClass(/\bdl\b/);
  await expect(tiles.nth(1).locator('.tag')).toHaveText(/\d+ late/);
  await tiles.nth(1).click();
  await page.waitForSelector('#view[data-route="#/prazos"]');
  const panel = page.getByRole('region', { name: 'My deadlines' });
  await expect(panel.locator('.pz-g.late + .pz-l .pz-r[data-id="checkout:4"]')).toBeVisible();
  await expect(panel.locator('.pz-g.today + .pz-l .pz-r[data-id="checkout:5"]')).toBeVisible();
  await expect(panel.locator(`.pz-g.${week ? 'week' : 'later'} + .pz-l .pz-r[data-id="checkout:7"]`)).toBeVisible();
  await expect(panel.locator('.pz-g.later + .pz-l .pz-r[data-id="checkout:6"]')).toBeVisible();
  await expect(panel.locator('.pz-r[data-id="checkout:4"]')).toContainText('3 d late');
  await expect(panel.locator('.pz-r[data-id="checkout:5"]')).toContainText('Acme Checkout');
  await expect(panel.locator('.pz-r[data-id="checkout:5"]')).toContainText('With you');
  await expect(panel.locator('.pz-foot')).toContainText('With AnyBoard Cloud');
  await panel.locator('.pz-r[data-id="checkout:5"]').click();
  await page.waitForSelector('#view[data-route="#/b/checkout/c/5"]');
  await page.waitForSelector('#drawer.on');
});

test('My deadlines switches to the board table with Left and who the card is with, keeps that choice apart from the boards, and goes back to the list', async ({ home, open, page }) => {
  seed(home.env);
  await open('#/prazos');
  await page.waitForSelector('.pz-r');
  await expect(page.locator('#tb-list')).toHaveAttribute('aria-pressed', 'true');
  await page.click('#tb-table');
  const table = page.locator('#table.pz-tbl');
  await expect(table).toBeVisible();
  await expect(table.locator('th').last()).toHaveText('Left');
  await expect(table.locator('tr.r[data-id="checkout:4"]')).toContainText('3 d late');
  await expect(table.locator('tr.r[data-id="checkout:5"]')).toContainText('With you');
  await expect(page.locator('.pz-r')).toHaveCount(0);
  await page.goto(page.url().replace('#/prazos', '#/b/checkout'));
  await page.waitForSelector('#view[data-route="#/b/checkout"]');
  await expect(page.locator('#board')).toBeVisible();
  await page.goto(page.url().replace('#/b/checkout', '#/prazos'));
  await expect(page.locator('#table.pz-tbl')).toBeVisible();
  await page.click('#tb-list');
  await expect(page.locator('.pz-r[data-id="checkout:4"]')).toBeVisible();
});

test('the avatar menu item My deadlines shows the late count and opens #/prazos', async ({ home, open, page }) => {
  seed(home.env);
  await open('#/');
  await page.click('#profile');
  const item = page.locator('#ctx-menu').getByRole('menuitem', { name: 'My deadlines' });
  await expect(item).toContainText(/\d+ late/);
  await item.click();
  await page.waitForSelector('#view[data-route="#/prazos"]');
  await expect(page.locator('#ctx-menu')).toHaveCount(0);
  await expect(page.getByRole('region', { name: 'My deadlines' })).toBeVisible();
});

test('a deadline of today with a time shows "by HH:MM", in the list and the table, and is late once its time has passed', async ({ home, open, page }) => {
  cli(home.env, 'set', '5', '--due', `${day(0)}T23:59`, '--board', 'checkout');
  cli(home.env, 'set', '7', '--due', `${day(0)}T00:00`, '--board', 'checkout');
  await open('#/prazos');
  const panel = page.getByRole('region', { name: 'My deadlines' });
  await expect(panel.locator('.pz-g.today + .pz-l .pz-r[data-id="checkout:5"] .pz-t small')).toHaveText('by 23:59');
  await expect(panel.locator('.pz-g.late + .pz-l .pz-r[data-id="checkout:7"] .pz-t small')).toHaveText('was due at 00:00');
  await page.click('#tb-table');
  const row = page.locator('#table.pz-tbl tr.r[data-id="checkout:5"]');
  await expect(row).toContainText('23:59');
  await expect(row.locator('.left')).toHaveText('by 23:59');
  await page.click('#tb-list');
});

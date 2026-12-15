import { test, expect } from '../fixtures.mjs';

test('the Filters button opens a panel anchored under it, with no overlay', async ({ open, page }) => {
  await open('#/b/checkout');
  await expect(page.locator('#fpanel')).toBeHidden();
  await page.click('#fbtn');
  await expect(page.locator('#fpanel')).toBeVisible();
  const b = await page.locator('#fbtn').boundingBox();
  const p = await page.locator('#fpanel').boundingBox();
  expect(p.y).toBeGreaterThanOrEqual(b.y + b.height);
  expect(Math.abs(p.x - b.x)).toBeLessThan(2);
  await expect(page.locator('.veil.on, .scrim, [aria-modal="true"]')).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(page.locator('#fpanel')).toBeHidden();
  await page.click('#fbtn');
  await page.mouse.click(1200, 700);
  await expect(page.locator('#fpanel')).toBeHidden();
});

test('filtering by assignee and by tag writes the query, keeps only matching cards, and Clear brings the board back', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('#fbtn');
  await page.click('.fo:has-text("With me")');
  await expect(page.locator('#board .c')).toHaveCount(1);
  expect(await page.locator('#board .c').getAttribute('data-id')).toBe('4');
  expect(await page.inputValue('#filter')).toBe('for:me');
  await expect(page.locator('#fbtn .cnt')).toHaveText('1');
  await expect(page.locator('.fo:has-text("With me")')).toHaveAttribute('aria-pressed', 'true');
  await page.click('.fo:has-text("With me")');
  await expect(page.locator('#board .c')).toHaveCount(7);
  await page.click('.fo:has-text("Critical")');
  await expect(page.locator('#board .c')).toHaveCount(1);
  expect(await page.locator('#board .c').getAttribute('data-id')).toBe('3');
  expect(await page.inputValue('#filter')).toBe('tag:Critical');
  await page.click('.fo:has-text("High")');
  await page.fill('#fre', 'FRAUD|tax');
  await expect(page.locator('#fpanel .rx small')).toHaveText('1 card');
  expect(await page.inputValue('#filter')).toBe('tag:Critical p:high re:"FRAUD|tax"');
  await expect(page.locator('#fbtn')).toContainText('3 filters on');
  await page.click('.fclear');
  await expect(page.locator('#board .c')).toHaveCount(7);
  expect(await page.inputValue('#filter')).toBe('');
  await expect(page.locator('#fbtn .cnt')).toHaveCount(0);
  await expect(page.locator('.fo[aria-pressed="true"]')).toHaveCount(0);
});

test('a regex the server rejects shows the error and keeps the board', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('#fbtn');
  await page.fill('#fre', '(');
  await page.waitForSelector('.filter .err');
  expect(await page.innerText('.filter .err')).toContain('invalid regex');
  await expect(page.locator('#board .c')).toHaveCount(7);
});

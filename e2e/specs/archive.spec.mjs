import { test, expect, api, cli } from '../fixtures.mjs';

test('the ··· menu archives the Review column with its card, right-click archives card 6, and Archived in the top bar restores both', async ({ open, page, base, home }) => {
  cli(home.env, 'column', 'review', '--title', 'Review', '--status', 'final', '--after', 'doing', '--board', 'checkout');
  cli(home.env, 'move', '5', 'review', '--board', 'checkout');
  await open('#/b/checkout');

  await page.click('.col[data-col="todo"] .dots');
  await expect(page.locator('.col[data-col="todo"] .menu button', { hasText: 'Archive column' })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await page.click('.col[data-col="review"] .dots');
  await expect(page.locator('.col[data-col="review"] .menu button.fi').nth(1)).toHaveText(/Archive column\s*leaves the board with its 1 cards/);
  await page.locator('.col[data-col="review"] .menu button', { hasText: 'Archive column' }).click();
  await page.waitForFunction(`() => !document.querySelector('.col[data-col="review"]') && !document.querySelector('.c[data-id="5"]')`);
  await expect(page.locator('#toast')).toHaveText('Column Review archived. Restore it from Archived.');

  await page.click('.c[data-id="6"]', { button: 'right' });
  await page.locator('#ctx-menu button', { hasText: 'Archive' }).click();
  await expect.poll(async () => {
    const [, a] = await api(base, '/api/b/checkout/archived');
    return [a.columns.map((c) => c.key), a.cards.map((c) => c.id)];
  }).toEqual([['review'], ['5', '6']]);
  await expect(page.locator('.c[data-id="6"]')).toHaveCount(0);

  await page.click('#tb-arch');
  const panel = page.locator('#arch');
  await expect(panel.locator('.r')).toHaveCount(2);
  await expect(panel.locator('.r').first()).toContainText('Review');
  await expect(panel.locator('.r').first()).toContainText('column · 1 cards');
  await expect(panel.locator('.r').nth(1)).toContainText('#6');
  await panel.locator('.r', { hasText: 'Review' }).getByRole('button', { name: 'Restore' }).click();
  await page.waitForSelector('.col[data-col="review"] .c[data-id="5"]');
  await expect(panel.locator('.r')).toHaveCount(1);
  await panel.locator('.r', { hasText: '#6' }).getByRole('button', { name: 'Restore' }).click();
  await page.waitForSelector('.c[data-id="6"]');
  await expect(panel.locator('.empty')).toHaveText('Nothing archived on this board.');
  await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0);
});

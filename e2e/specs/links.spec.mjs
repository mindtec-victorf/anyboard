import { test, expect, api } from '../fixtures.mjs';

test('Links opens under its button; a link is added with the icon of its site, pinned on top, opened and removed', async ({ open, page, base }) => {
  await page.context().route('https://www.figma.com/**', (r) => r.fulfill({ body: 'figma' }));
  await open('#/b/checkout');
  await page.click('#links-btn');
  const menu = page.locator('#links-menu');
  await expect(menu).toContainText('No links yet');
  await expect(page.locator('.veil.on, .scrim')).toHaveCount(0);
  const btn = await page.locator('#links-btn').boundingBox();
  const box = await menu.boundingBox();
  expect(Math.abs(box.y - (btn.y + btn.height + 6))).toBeLessThan(2);

  await menu.getByRole('button', { name: 'Add link' }).click();
  await page.fill('#lk-url', 'javascript:alert(1)');
  await menu.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(page.locator('#toast')).toContainText('http://');
  await page.fill('#lk-url', 'https://www.figma.com/file/brand');
  await expect(menu.locator('.pick.on')).toHaveAttribute('data-icon', 'figma');
  await page.fill('#lk-name', 'Brand · Figma');
  await page.keyboard.press('Enter');
  const row = menu.locator('.it', { hasText: 'Brand · Figma' });
  await expect(row).toContainText('figma.com');
  await expect.poll(async () => (await api(base, '/api/b/checkout'))[1].board.bookmarks).toEqual([{ url: 'https://www.figma.com/file/brand', name: 'Brand · Figma', icon: 'figma', pinned: false }]);

  await row.getByRole('button', { name: /^Favorite/ }).click();
  const fav = page.locator('#top a.fav[title="Brand · Figma"]');
  await expect(fav).toHaveAttribute('href', 'https://www.figma.com/file/brand');
  await expect(fav).toHaveAttribute('rel', 'noopener noreferrer');
  await expect(row.locator('.star')).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(async () => (await api(base, '/api/b/checkout'))[1].board.bookmarks[0].pinned).toBe(true);

  const popup = page.waitForEvent('popup');
  await row.locator('a.go').click();
  await expect(await popup).toHaveURL('https://www.figma.com/file/brand');

  await menu.getByRole('button', { name: 'Manage' }).click();
  await row.getByRole('button', { name: 'Remove Brand · Figma' }).click();
  await expect(menu).toContainText('No links yet');
  await expect(fav).toHaveCount(0);
  await expect.poll(async () => (await api(base, '/api/b/checkout'))[1].board.bookmarks).toBeUndefined();
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
});

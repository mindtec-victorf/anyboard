import { test, expect, api } from '../fixtures.mjs';

/**
 * Returns card `id` of board `board` as the API gives it.
 * @param {string} base
 * @param {string} board
 * @param {string} id
 * @returns {Promise<any>}
 */
const card = async (base, board, id) => (await api(base, `/api/b/${board}/cards/${id}`))[1];

test('+ Link searches every board and links the card; the linked card opens and links back; the description is edited and set back from its history', async ({ open, page, base }) => {
  await open('#/b/checkout/c/5');
  await page.click('#drawer #link-add');
  const res = page.locator('#drawer .vres');
  await expect(res).toHaveCSS('position', 'absolute');
  await page.fill('#link-q', 'API reference');
  await res.locator('button[data-ref="docs-site:2"]').click();
  const row = page.locator('#drawer .vin li', { hasText: 'API reference' });
  await row.waitFor();
  expect(await row.innerText()).toContain('#2 API reference');
  expect(await row.locator('.d').innerText()).toBe('→');
  await expect.poll(async () => (await card(base, 'checkout', '5')).related).toEqual(['docs-site:2']);

  await row.locator('a').click();
  await page.waitForFunction("() => location.hash === '#/b/docs-site/c/2'");
  const back = page.locator('#drawer .vin li', { hasText: 'Mobile wallet' });
  await back.waitFor();
  expect(await back.locator('.d').innerText()).toBe('←');
  await expect(back.locator('.x')).toHaveCount(0);

  await open('#/b/checkout/c/5');
  const before = (await card(base, 'checkout', '5')).md;
  await page.click('#drawer #edit-text');
  await page.fill('#text-box', 'Ship the wallet with Apple Pay first.\n');
  await page.click('#save-text');
  await page.waitForFunction("() => document.querySelector('#drawer .optext')?.innerText.includes('Apple Pay')");
  await expect(page.locator('#drawer .op .edited')).toContainText('edited by');
  const ver = page.locator('#drawer .ver');
  await expect(ver.locator('.vdiff .add')).toContainText('Ship the wallet with Apple Pay first.');
  await ver.locator('.vold').click({ button: 'right' });
  await expect(page.locator('#ctx-menu button')).toHaveText(['Reply', 'Set as description', 'Copy text']);
  await page.locator('#ctx-menu button', { hasText: 'Set as description' }).click();
  await expect.poll(async () => (await card(base, 'checkout', '5')).md).toBe(before);
  await expect(page.locator('#drawer .ver')).toHaveCount(2);
  const evs = (await card(base, 'checkout', '5')).events.filter((e) => e.kind === 'text');
  expect(evs.map((e) => e.md)).toEqual(['Ship the wallet with Apple Pay first.\n', before]);
});

test('Links opens under its button; a link is added with the icon of its site, pinned on top, opened and removed', async ({ open, page, base }) => {
  await page.context().route('https://www.figma.com/**', (r) => r.fulfill({ body: 'figma' }));
  await open('#/b/checkout');
  await expect(page.locator('#links-btn')).toHaveAttribute('aria-expanded', 'false');
  await page.click('#links-btn');
  const menu = page.locator('#links-menu');
  await expect(menu).toContainText('No links yet');
  await expect(page.locator('#links-btn')).toHaveAttribute('aria-expanded', 'true');
  expect(await page.locator('#links-btn').evaluate((b) => getComputedStyle(b).boxShadow)).toMatch(/rgb\(29, 100, 216\) 0px 0px 0px 2px/);
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
  await expect(page.locator('#links-btn')).toHaveAttribute('aria-expanded', 'false');
  await page.click('#links-btn');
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
  const [pri, alt, form] = await Promise.all([menu.locator('.ft .pri').boundingBox(), menu.locator('.ft .alt').boundingBox(), menu.boundingBox()]);
  expect(pri.width).toBeLessThan(form.width / 2);
  expect(alt.width).toBeLessThan(pri.width + 40);
  expect(alt.height).toBeLessThan(pri.height);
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

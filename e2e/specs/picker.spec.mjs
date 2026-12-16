import { readdirSync, unlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test, expect, api } from '../fixtures.mjs';

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');

/**
 * Returns a page expression that is true once the visible wall layer's background image passes `test` (a JS expression over `bg`).
 * @param {string} cond
 * @returns {string}
 */
const wallShows = (cond) => `() => [...document.querySelectorAll('.wall')].some(w => { const bg = w.style.backgroundImage; return w.style.opacity === '1' && (${cond}); })`;

test('a gradient becomes the background, shows behind the board and survives a reload; no search box without a Pexels key', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await page.locator('button.pill', { hasText: 'Background' }).click();
  await page.waitForSelector('#picker.on');
  await expect(page.locator('#picker .pq')).toHaveCount(0);
  await page.click('#picker button[aria-label="Gradient sea"]');
  await page.waitForFunction(wallShows("bg.includes('15, 76, 92')"));
  await expect.poll(async () => (await api(base, '/api/b/checkout'))[1].board.background).toEqual({ kind: 'gradient', id: 'sea' });
  await page.reload();
  await page.waitForSelector('#view[data-route="#/b/checkout"]');
  await page.waitForFunction(wallShows("bg.includes('15, 76, 92')"));
});

test('an uploaded image becomes the background once it has loaded', async ({ open, page, base, home }) => {
  await open('#/b/checkout');
  await page.locator('button.pill', { hasText: 'Background' }).click();
  await page.waitForSelector('#picker.on');
  const file = join(home.tmp, 'sky.png');
  writeFileSync(file, PNG);
  const chooser = page.waitForEvent('filechooser');
  await page.click('#picker .up');
  await (await chooser).setFiles(file);
  await page.waitForFunction(wallShows("bg.includes('/api/b/checkout/background')"));
  await expect.poll(async () => (await api(base, '/api/b/checkout'))[1].board.background?.kind).toBe('upload');
});

test('a board with no background shows a built-in photo; the picker lists 8 photos and picking one shows its credit', async ({ open, page, base }) => {
  await open('#/b/docs-site');
  await page.waitForFunction(wallShows("bg.includes('/backgrounds/p')"));
  await page.locator('button.pill', { hasText: 'Background' }).click();
  await page.waitForSelector('#picker.on');
  const photos = page.locator('#picker .pg button[aria-label^="Photo by"]');
  await expect(photos).toHaveCount(8);
  await photos.nth(5).click();
  await page.waitForFunction("() => document.getElementById('credit').textContent.includes('Roberto_Nickson')");
  await expect.poll(async () => (await api(base, '/api/b/docs-site'))[1].board.background).toEqual({ kind: 'builtin', id: 'p2559941' });
});

test('when a photo cannot be downloaded, the board shows its gradient and no credit', async ({ open, page, home }) => {
  const photos = join(home.tmp, 'photos');
  for (const f of readdirSync(photos)) unlinkSync(join(photos, f));
  await open('#/b/docs-site');
  await page.waitForFunction(wallShows("bg.startsWith('linear-gradient')"));
  expect(await page.innerText('#credit')).toBe('');
});

test('leaving the board closes the background popover', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.locator('button.pill', { hasText: 'Background' }).click();
  await page.waitForSelector('#picker.on');
  await page.click('button.logo');
  await page.waitForSelector('#home');
  await expect(page.locator('#picker')).toHaveCount(0);
});

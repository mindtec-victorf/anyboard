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
  await expect(page.locator('#ctx-menu button')).toHaveText(['Set as description', 'Copy text']);
  await page.locator('#ctx-menu button', { hasText: 'Set as description' }).click();
  await expect.poll(async () => (await card(base, 'checkout', '5')).md).toBe(before);
  await expect(page.locator('#drawer .ver')).toHaveCount(2);
  const evs = (await card(base, 'checkout', '5')).events.filter((e) => e.kind === 'text');
  expect(evs.map((e) => e.md)).toEqual(['Ship the wallet with Apple Pay first.\n', before]);
});

import { test, expect, api, writes } from '../fixtures.mjs';

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');

/**
 * Attaches a one-pixel png named `name` to card `id` of the checkout board.
 * @param {string} base
 * @param {string} id
 * @param {string} name
 */
async function attachPng(base, id, name) {
  const r = await fetch(`${base}/api/b/checkout/cards/${id}/files`, { method: 'POST', headers: { ...await writes(base), 'X-Filename': name }, body: PNG });
  expect(r.status).toBe(201);
}

/**
 * Returns card `id` of the checkout board as the API gives it.
 * @param {string} base
 * @param {string} id
 * @returns {Promise<any>}
 */
const card = async (base, id) => (await api(base, `/api/b/checkout/cards/${id}`))[1];

test('set cover takes an image attached to the card and refuses any other name', async ({ base }) => {
  await attachPng(base, '3', 'capa.png');
  const [ok] = await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '3', changes: { cover: 'capa.png' } }] });
  expect(ok).toBe(200);
  expect((await card(base, '3')).cover).toBe('capa.png');
  const [bad, err] = await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '3', changes: { cover: 'fraud-checks-prd.md' } }] });
  expect(bad).toBeGreaterThanOrEqual(400);
  expect(JSON.stringify(err)).toContain('cover must be an image attached to card');
});

test('a card with a cover shows it on the board and at the top of the open card, with the title over it', async ({ open, page, base }) => {
  await attachPng(base, '3', 'capa.png');
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '3', changes: { cover: 'capa.png' } }] });
  await open('#/b/checkout');
  await expect(page.locator('button.c[data-id="3"] .cover')).toHaveCount(1);
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on .dbar.cov');
  expect(await page.innerText('#drawer .dbar.cov .ttl')).toBe('Fraud checks');
  const order = await page.locator('#drawer .dbar > button').evaluateAll((bs) => bs.map((b) => [Number(getComputedStyle(b).order), b.getAttribute('aria-label')]).sort((a, b) => a[0] - b[0]).map((x) => x[1]));
  expect(order).toEqual(['Send to an agent', 'Full width', 'Change cover', 'More', 'Close']);
});

test('the ··· menu changes and removes the cover and picks the card color; the chip row has no Card color', async ({ open, page, base }) => {
  await attachPng(base, '3', 'capa.png');
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '3', changes: { cover: 'capa.png' } }] });
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on .dbar.cov');
  await expect(page.locator('#drawer .chips')).not.toContainText('Card color');
  await page.click('#drawer .dbar button.dmenu');
  const menu = page.locator('#ctx-menu');
  await expect(menu).toContainText('Change cover');
  await expect(menu).toContainText('Remove cover');
  await expect(menu).toContainText('Card color');
  await expect(menu.locator('button.sw')).toHaveCount(6);
  await menu.locator('button.sw[aria-label="#7b61ff"]').click();
  await expect.poll(async () => (await card(base, '3')).color).toBe('#7b61ff');
  await expect.poll(async () => {
    if (!(await menu.count())) await page.click('#drawer .dbar button.dmenu');
    const on = menu.locator('button.sw.on');
    const color = (await on.count()) ? await on.getAttribute('aria-label') : null;
    if (color !== '#7b61ff') await page.keyboard.press('Escape');
    return color;
  }, { timeout: 10000 }).toBe('#7b61ff');
  await page.locator('#ctx-menu button', { hasText: 'Remove cover' }).click();
  await expect.poll(async () => (await card(base, '3')).cover ?? null).toBeNull();
  await page.waitForSelector('#drawer.on .dbar:not(.cov)');
});

test('Change cover opens the cover choices at once', async ({ open, page, base }) => {
  await attachPng(base, '3', 'capa.png');
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on .dbar');
  await page.click('#drawer .dbar button.dmenu');
  await expect(page.locator('#ctx-menu .sub')).toHaveCount(0);
  await page.locator('#ctx-menu .mi', { hasText: 'Add cover' }).click();
  const menu = page.locator('#ctx-menu');
  await expect(menu.locator('.mi', { hasText: 'capa.png' })).toBeVisible();
  await expect(menu.locator('.mi', { hasText: 'Upload image…' })).toBeVisible();
});

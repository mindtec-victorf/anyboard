import { test, expect, api } from '../fixtures.mjs';

test('a comment shows the initial of a named person, mention chips, reactions with counts and its answer in the thread; its right click sets it as the description', async ({ open, page, base }) => {
  await api(base, '/api/ops', { board: 'checkout', by: 'user:Ana', ops: [{ op: 'message', card: '6', text: '@[Bruno](user:Bruno) consegue a luz do forno?' }] });
  await api(base, '/api/ops', { board: 'checkout', by: 'user:Bruno', ops: [{ op: 'reply', card: '6', n: 1, text: 'Consigo. @[claude-igor](agent:claude-igor) usa a do @[Docs site refresh](board:docs-site).' }, { op: 'react', card: '6', n: 1, emoji: '👍' }, { op: 'react', card: '6', n: 1, emoji: '🔥' }] });
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'react', card: '6', n: 1, emoji: '👍' }] });
  await open('#/b/checkout/c/6');
  const mw = page.locator('#drawer .mw').last();
  await mw.waitFor();
  await expect(mw.locator('.msg > .av.pp')).toHaveText('A');
  await expect(mw.locator('.msg .mn.p')).toHaveText('@Bruno');
  await expect(mw.locator('.msg .rxe')).toHaveText(['👍 2', '🔥 1']);
  await expect(mw.locator('.msg .rxe.me')).toHaveText('👍 2');
  await expect(mw.locator('.thr .rep .av.pp')).toHaveText('B');
  await expect(mw.locator('.thr .mn.a')).toHaveText('claude-igor');
  await expect(mw.locator('.thr a.mn.q[href="#/b/docs-site"]')).toHaveText('Docs site refresh');
  await mw.locator('.msg .md').click({ button: 'right' });
  await expect(page.locator('#ctx-menu.cmt .mi-i')).toHaveCount(5);
  await page.locator('#ctx-menu button', { hasText: 'Set as description' }).click();
  await expect.poll(async () => (await api(base, '/api/b/checkout/cards/6'))[1].md).toBe('@[Bruno](user:Bruno) consegue a luz do forno?');
});

test('a tall image in a comment stays 160 px high at its own proportion; a click shows it full screen, and Esc or a click outside closes it', async ({ open, page, base }) => {
  await open('#/b/checkout');
  const b64 = await page.evaluate(() => {
    const c = document.createElement('canvas');
    c.width = 100;
    c.height = 1000;
    c.getContext('2d').fillRect(0, 0, 100, 1000);
    return c.toDataURL('image/png').split(',')[1];
  });
  await page.route('**/api/b/checkout/cards/6/files/tall.png', (r) => r.fulfill({ contentType: 'image/png', body: Buffer.from(b64, 'base64') }));
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'message', card: '6', text: 'Tall: ![tall.png](/api/b/checkout/cards/6/files/tall.png)' }] });
  await open('#/b/checkout/c/6');
  const img = page.locator('#drawer img.shot');
  await expect.poll(async () => Math.round((await img.boundingBox())?.height ?? 0)).toBe(160);
  expect(Math.round((await img.boundingBox()).width)).toBe(16);
  await img.click();
  const full = page.locator('#veil.on > img.full');
  await expect(full).toBeVisible();
  expect((await full.boundingBox()).height).toBeGreaterThan(400);
  await page.keyboard.press('Escape');
  await expect(full).toHaveCount(0);
  await expect(page.locator('#drawer.on')).toBeVisible();
  await img.click();
  await expect(full).toBeVisible();
  await page.mouse.click(5, 5);
  await expect(full).toHaveCount(0);
});

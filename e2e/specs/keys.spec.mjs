import { test, expect, api, SETTLED } from '../fixtures.mjs';

const CONTRAST = `(sel) => {
  const lum = (c) => { const [r, g, b] = c.match(/[\\d.]+/g).slice(0, 3).map(Number).map(v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const bg = (el) => { for (let e = el; e; e = e.parentElement) { const c = getComputedStyle(e).backgroundColor; const a = c.match(/[\\d.]+/g); if (a && (a.length < 4 || Number(a[3]) > 0.9)) return c; } return 'rgb(255,255,255)'; };
  return [...document.querySelectorAll(sel)].filter(e => e.offsetParent && e.textContent.trim()).map(e => {
    const a = lum(getComputedStyle(e).color), b = lum(bg(e));
    return { text: e.textContent.trim().slice(0, 30), ratio: (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05) };
  });
}`;

test('j selects the first card, l the next column, Enter opens it, Esc closes it, and 4 moves it to Final touches', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await page.keyboard.press('j');
  const first = await page.evaluate('document.activeElement.dataset.id');
  expect(first).toBeTruthy();
  await expect(page.locator(`.c.sel[data-id="${first}"]`)).toHaveCount(1);
  await page.keyboard.press('l');
  const second = await page.evaluate('document.activeElement.dataset.id');
  expect(second).not.toBe(first);
  await page.keyboard.press('Enter');
  await page.waitForSelector('#drawer.on');
  expect(await page.evaluate('location.hash')).toBe(`#/b/checkout/c/${second}`);
  await page.keyboard.press('Escape');
  await page.waitForFunction("location.hash === '#/b/checkout'");
  await page.keyboard.press('4');
  await page.waitForFunction(`document.querySelector('.col[data-col="final"] .c[data-id="${second}"]')`);
  await expect.poll(async () => (await api(base, `/api/b/checkout/cards/${second}`))[1].column).toBe('final');
});

test('Esc closes a card that is still loading, and its late answer does not open it again', async ({ open, page }) => {
  await open('#/b/checkout');
  let answer;
  const held = new Promise((resolve) => { answer = resolve; });
  await page.route('**/api/b/checkout/cards/3?*', async (route) => {
    await held;
    await route.continue();
  });
  const late = page.waitForResponse((r) => r.url().includes('/api/b/checkout/cards/3?'));
  await page.evaluate("location.hash = '#/b/checkout/c/3'");
  await page.waitForSelector('#drawer.on .skel');
  await page.keyboard.press('Escape');
  await page.waitForFunction("location.hash === '#/b/checkout'");
  await expect(page.locator('#drawer.on')).toHaveCount(0);
  answer();
  await (await late).finished();
  await page.waitForTimeout(200);
  await expect(page.locator('#drawer.on')).toHaveCount(0);
  expect(await page.evaluate('location.hash')).toBe('#/b/checkout');
});

test('Ctrl K opens the palette with its first item selected; typing keeps the first line selected', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.keyboard.press('Control+k');
  await page.waitForSelector('.pal input');
  const first = page.locator('.pal .it').first();
  await expect(first).toHaveClass(/\bon\b/);
  await expect(first).toHaveAttribute('aria-selected', 'true');
  await expect(page.locator('.pal input')).toHaveAttribute('aria-activedescendant', 'pal-0');
  await page.keyboard.type('passkey');
  await page.locator('.pal .it', { hasText: 'New card “passkey”' }).waitFor();
  await expect(page.locator('.pal .it.on')).toHaveCount(1);
  await expect(page.locator('.pal .it').first()).toHaveClass(/\bon\b/);
});

test('Ctrl K opens the palette; a query lists matching cards across boards, the first line comes selected and Enter opens it', async ({ open, page }) => {
  await open('#/');
  await page.keyboard.press('Control+k');
  await page.waitForSelector('.pal input');
  await page.keyboard.type('fraud');
  await page.locator('.pal .it', { hasText: 'Fraud checks' }).waitFor();
  await expect(page.locator('.pal .it.on')).toContainText('Fraud checks');
  await page.keyboard.press('Enter');
  await page.waitForFunction("location.hash === '#/b/checkout/c/3'");
  await page.waitForSelector('#drawer.on');
});

test('Ctrl K opens a centered panel over a darkened page, with Alt N on the new card and the column dot on a card hit; Ctrl Enter runs the deep search, and Enter opens the first hit', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.keyboard.press('Control+k');
  await page.waitForSelector('.pal input');
  const pal = await page.locator('.pal').boundingBox();
  const vw = page.viewportSize().width;
  expect(Math.abs(pal.x + pal.width / 2 - vw / 2)).toBeLessThan(2);
  expect(await page.evaluate("getComputedStyle(document.getElementById('veil')).backgroundColor")).not.toBe('rgba(0, 0, 0, 0)');
  await page.keyboard.type('passkey');
  await page.locator('.pal .it', { hasText: 'New card “passkey”' }).waitFor();
  await expect(page.locator('.pal .it', { hasText: 'New card “passkey”' }).locator('.k')).toHaveText('Alt N');
  await expect(page.locator('.pal .deep')).toBeVisible();
  await expect(page.locator('.pal .deep b')).toHaveText('Ctrl Enter');
  await page.keyboard.press('Control+Enter');
  const hit = page.locator('.pal .it', { hasText: 'Which domain should the passkey use?' });
  await hit.waitFor();
  await expect(page.locator('.pal .g').first()).toHaveText('Deep search · 1 result in 1 card');
  await expect(hit.locator('.ty')).toHaveText('comment');
  await expect(hit).toContainText('#4 · claude-main commented');
  await expect(hit).toHaveClass(/\bon\b/);
  await page.keyboard.press('Enter');
  await page.waitForFunction("location.hash === '#/b/checkout/c/4'");
});

test('typing j, 4 or g h in the filter field types text and moves nothing', async ({ open, page, base }) => {
  await open('#/b/checkout');
  const before = (await api(base, '/api/b/checkout'))[1].cards;
  await page.click('#fbtn');
  await page.click('#filter');
  await page.keyboard.type('j4gh');
  expect(await page.inputValue('#filter')).toBe('j4gh');
  expect(await page.evaluate('location.hash')).toBe('#/b/checkout');
  expect((await api(base, '/api/b/checkout'))[1].cards).toEqual(before);
});

test('? lists the keys; g u goes to For you and g h home', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.keyboard.press('?');
  await page.waitForSelector('.help');
  expect(await page.innerText('.help')).toContain('Ctrl K');
  await page.keyboard.press('Escape');
  await page.keyboard.press('g');
  await page.keyboard.press('u');
  await page.waitForFunction("location.hash === '#/for-you'");
  await page.keyboard.press('g');
  await page.keyboard.press('h');
  await page.waitForFunction("location.hash === '#/'");
});

test('with reduced motion, switching to the table and back starts no animation; without it, the columns rise in', async ({ open, page }) => {
  await open('#/b/checkout');
  const reduced = await page.evaluate("matchMedia('(prefers-reduced-motion: reduce)').matches");
  await page.click('#tb-table');
  await page.click('#tb-board');
  const running = await page.evaluate('document.getAnimations().length');
  if (reduced) expect(running).toBe(0);
  else expect(running).toBeGreaterThan(0);
});

test('card text, chips, pills and drawer text reach a 4.5:1 contrast in the theme of the run', async ({ open, page }) => {
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on');
  await page.waitForFunction(SETTLED);
  const all = await page.evaluate(`(${CONTRAST})(${JSON.stringify('.c .num, .c .tt, .fv, .st, .who, .ask, #drawer .chip, #drawer .ev, #drawer .tabs button, #drawer .md, .filter input')})`);
  expect(all.filter((r) => r.ratio < 4.5)).toEqual([]);
});

test("the palette's veil draws no pseudo-element of its own, so a card's working ring and dot stay on the card", async ({ open, page }) => {
  await open('#/b/checkout');
  await page.keyboard.press('Control+k');
  await page.waitForSelector('#veil.on');
  const marks = await page.evaluate("['::before', '::after'].map(p => getComputedStyle(document.getElementById('veil'), p).content)");
  expect(marks).toEqual(['none', 'none']);
});

/**
 * Types `q` in the palette of the checkout board, delays every deep search answer by `ms` and runs the deep search with Ctrl Enter.
 * @param {import('@playwright/test').Page} page
 * @param {(path: string) => Promise<any>} open
 * @param {string} q
 * @param {number} ms
 * @returns {Promise<void>}
 */
const deepAfter = async (page, open, q, ms) => {
  await page.route('**/api/search?deep=1*', async (r) => {
    await new Promise((done) => setTimeout(done, ms));
    await r.continue();
  });
  await open('#/b/checkout');
  await page.keyboard.press('Control+k');
  await page.waitForSelector('.pal input');
  await page.keyboard.type(q);
  await page.locator('.pal .deep').waitFor();
  await page.keyboard.press('Control+Enter');
};

test('a slow deep search shows loading', async ({ open, page }) => {
  await deepAfter(page, open, 'passkey', 600);
  await expect(page.locator('.pal .stat')).toBeVisible();
  await expect(page.locator('.pal .wait')).toBeVisible();
  await expect(page.locator('.pal .wait')).toContainText('passkey');
  await page.locator('.pal .it', { hasText: 'Which domain should the passkey use?' }).waitFor();
  await expect(page.locator('.pal .stat')).toHaveCount(0);
  await expect(page.locator('.pal .wait')).toHaveCount(0);
});

test('a fast deep search shows no loading', async ({ open, page }) => {
  await page.addInitScript(() => {
    window.__loading = 0;
    new MutationObserver(() => { if (document.querySelector('.pal .stat, .pal .wait')) window.__loading++; }).observe(document, { subtree: true, childList: true });
  });
  await deepAfter(page, open, 'passkey', 20);
  await page.locator('.pal .it', { hasText: 'Which domain should the passkey use?' }).waitFor();
  expect(await page.evaluate('window.__loading')).toBe(0);
});

test('a new search replaces the list of the old one', async ({ open, page }) => {
  await deepAfter(page, open, 'passkey', 20);
  const hit = page.locator('.pal .it', { hasText: 'Which domain should the passkey use?' });
  await hit.waitFor();
  await page.fill('.pal input', 'wallet');
  await page.locator('.pal .it', { hasText: 'Mobile wallet' }).first().waitFor();
  await expect(hit).toHaveCount(0);
});

test('the copy button keeps its width', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('#links-btn');
  const menu = page.locator('#links-menu');
  await menu.getByRole('button', { name: 'Add link' }).click();
  await page.fill('#lk-url', 'https://example.test/a');
  await page.fill('#lk-name', 'Example');
  await page.keyboard.press('Enter');
  const manage = menu.locator('.ft .alt');
  await expect(manage.locator('.on')).toHaveText('Manage');
  const before = (await manage.boundingBox()).width;
  await manage.click();
  await expect(manage.locator('.on')).toHaveText('Done');
  expect((await manage.boundingBox()).width).toBe(before);
});

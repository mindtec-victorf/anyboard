import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { test, expect, api, cli, drag, SETTLED } from '../fixtures.mjs';

/**
 * Returns the data-id of every element matching `sel`, in page order.
 * @param {import('@playwright/test').Page} page
 * @param {string} sel
 * @returns {Promise<string[]>}
 */
const ids = (page, sel) => page.locator(sel).evaluateAll((els) => els.map((e) => e.dataset.id));

/**
 * Returns the visible due dates of the table, without the empty ones.
 * @param {import('@playwright/test').Page} page
 * @returns {Promise<string[]>}
 */
const dues = (page) => page.locator('#table tr.r td:nth-child(5) span[title]').evaluateAll((els) => els.map((e) => e.title));

test('the table shows the card number in a column of its own, leaves divider and link cards out, sorts by a header ascending, then descending, and the view survives a reload', async ({ open, page, base }) => {
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'add', card: '90', title: 'Design section', fields: { kind: 'divider' } }, { op: 'add', card: '91', title: 'Shared folder', fields: { kind: 'link', url: 'https://example.com/folder' } }] });
  const [, board] = await api(base, '/api/b/checkout');
  await open('#/b/checkout');
  await page.click('#tb-table');
  await page.waitForSelector('#table tr.r');
  expect((await page.locator('#table th').allInnerTexts()).slice(0, 6)).toEqual(['', 'Card', 'Column', 'Priority', 'Due', 'Held by']);
  await expect(page.locator('#table tr.r')).toHaveCount(board.cards.filter((c) => !c.kind).length);
  await expect(page.locator('#table tr.r', { hasText: 'Design section' })).toHaveCount(0);
  await expect(page.locator('#table tr.r', { hasText: 'Shared folder' })).toHaveCount(0);
  const first = page.locator('#table tr.r').first();
  await expect(first.locator('td').nth(0)).toHaveText(`#${await first.getAttribute('data-id')}`);
  await page.locator('#table th button', { hasText: 'Due' }).click();
  let due = await dues(page);
  expect(due).toEqual([...due].sort());
  await page.locator('#table th button', { hasText: 'Due' }).click();
  due = await dues(page);
  expect(due).toEqual([...due].sort().reverse());
  await page.reload();
  await page.waitForSelector('#table tr.r');
});

test('the timeline draws a card from (due − estimate) to its due date, and a click on its row opens the card', async ({ open, page, home }) => {
  const day = (n) => { const d = new Date(); d.setDate(d.getDate() + n); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`; };
  cli(home.env, 'set', '6', '--board', 'checkout', '--due', day(3), '--estimate', '2d');
  await open('#/b/checkout');
  await page.click('#tb-timeline');
  await page.waitForFunction(SETTLED);
  const bar = page.locator('#timeline .ln[data-id="6"] .b');
  await expect(bar).toHaveAttribute('title', `${day(2)} → ${day(3)} · estimate 2d`);
  expect(await bar.evaluate((b) => b.style.gridColumn)).toBe('9 / 11');
  expect(await page.locator('#timeline .hd .td').innerText()).toBe(String(new Date().getDate()));
  await page.locator('#timeline .ln[data-id="6"]').click();
  await page.waitForSelector('#drawer.on');
  await page.reload();
  await page.waitForSelector('#timeline .ln');
});

test('home shows For you first, a group per repository folder, and the archived board only after Show archived', async ({ open, page }) => {
  await open('#/');
  const tiles = await page.locator('.tile[data-board]').evaluateAll((els) => els.map((e) => e.dataset.board));
  expect(tiles[0]).toBe('user');
  expect(new Set(tiles.slice(1))).toEqual(new Set(['checkout', 'docs-site']));
  const groups = await page.locator('.grp').allInnerTexts();
  expect(groups.some((g) => g.endsWith('acme-checkout')) && groups.some((g) => g.endsWith('acme-docs'))).toBe(true);
  await page.click('.showarch');
  await page.waitForSelector('.tile[data-board="poc"]');
  expect(await page.innerText('.tile[data-board="checkout"]')).toContain('agents working');
});

test('clicking a home tile opens that board', async ({ open, page }) => {
  await open('#/');
  await page.click('.tile[data-board="docs-site"]');
  await page.waitForFunction("() => location.hash === '#/b/docs-site'");
  await page.waitForSelector('#board .col');
});

test("on For you, reordering a column stores the person's order and leaves the source board's order alone", async ({ open, page, base, home }) => {
  cli(home.env, 'set', '5', '--board', 'checkout', '--for', 'user', '--block', 'legal');
  await open('#/for-you');
  const col = '.col[data-col="blocked"]';
  const before = await ids(page, `${col} .c`);
  expect(before).toHaveLength(2);
  page.on('request', (r) => { if (r.method() !== 'GET') console.log('L12REQ', r.method(), r.url(), r.postData()); });
  page.on('console', (m) => console.log('L12CONSOLE', m.type(), m.text()));
  page.on('pageerror', (e) => console.log('L12PAGEERROR', String(e)));
  console.log('L12BEFORE', JSON.stringify(before));
  await page.evaluate(() => {
    window.__l12 = [];
    for (const t of ['dragstart', 'dragenter', 'dragover', 'dragleave', 'drop', 'dragend']) document.addEventListener(t, (e) => { const l = `${t} ${e.target?.className} col=${e.target?.closest?.('.col')?.dataset.col} y=${e.clientY} prevented=${e.defaultPrevented} effect=${e.dataTransfer?.dropEffect}`; if (window.__l12.at(-1) !== l) window.__l12.push(l); }, false);
    const f = window.fetch;
    window.fetch = (u, o) => { window.__l12.push(`fetch ${o?.method || 'GET'} ${u} ${o?.body || ''}`.slice(0, 300)); return f(u, o); };
  });
  await drag(page, `${col} .c[data-id="${before[1]}"]`, `${col} .c[data-id="${before[0]}"]`, 4);
  await page.waitForTimeout(1000);
  console.log('L12PROBE', JSON.stringify(await page.evaluate(() => window.__l12.filter((x) => !x.startsWith('fetch GET')))));
  await page.waitForFunction(`() => document.querySelector('${col} .c').dataset.id === '${before[1]}'`);
  await page.waitForTimeout(500);
  console.log('L12AFTER', JSON.stringify((await api(base, '/api/b/user'))[1].cards.map((c) => [c.id, c.column])));
  await expect.poll(async () => {
    const order = (await api(base, '/api/b/user'))[1].cards.map((c) => c.id);
    return order.indexOf(before[1]) < order.indexOf(before[0]);
  }).toBe(true);
  const src = (await api(base, '/api/b/checkout'))[1].cards.map((c) => c.id);
  expect(src).toEqual([...src].sort((x, y) => Number(x) - Number(y)));
});

test('dropping a card an agent holds on For you Done asks first; Cancel keeps it, Deliver moves it to done and ends the claim', async ({ open, page, base, home }) => {
  cli(home.env, 'claim', '4', '--board', 'checkout', '--as', 'codex-tests', '--sem-checklist', 'demo');
  await open('#/for-you');
  const drop = async () => {
    for (let i = 0; i < 3; i++) {
      await page.waitForSelector('.c[data-id="checkout:4"]');
      await page.waitForFunction(SETTLED);
      await drag(page, '.c[data-id="checkout:4"]', '.col[data-col="done"] .cards').catch(() => {});
      if (await page.waitForSelector('.dialog', { timeout: 5000 }).then(() => true, () => false)) return;
    }
  };
  await drop();
  await page.waitForSelector('.dialog');
  expect(await page.innerText('.dialog')).toContain('codex-tests');
  await page.locator('.dialog button', { hasText: 'Cancel' }).click();
  expect((await api(base, '/api/b/checkout/cards/4'))[1].column).not.toBe('done');
  await drop();
  await page.waitForSelector('.dialog');
  await page.locator('.dialog button', { hasText: 'Deliver' }).click();
  await page.waitForFunction(`() => !document.querySelector('.c[data-id="checkout:4"]')`);
  await expect.poll(async () => {
    const c = (await api(base, '/api/b/checkout/cards/4'))[1];
    return [c.column, c.claimed_by];
  }).toEqual(['done', null]);
});

test("home groups are named by the folder's last name, and by the whole path when two groups share it", async ({ open, page, home }) => {
  await open('#/');
  expect((await page.locator('.grp').allInnerTexts()).sort()).toEqual(['acme-checkout', 'acme-docs']);
  const other = join(home.tmp, 'other', 'acme-docs');
  mkdirSync(other, { recursive: true });
  cli(home.env, 'init', 'docs-2', '--title', 'Docs again', '--repo', other);
  await page.reload();
  await page.waitForSelector('.tile[data-board="docs-2"]');
  const names = await page.locator('.grp').allInnerTexts();
  expect(names).toContain('acme-checkout');
  const docs = names.filter((n) => n.endsWith('acme-docs'));
  expect(docs).toHaveLength(2);
  expect(docs).not.toContain('acme-docs');
});

test("with no active board the home shows the welcome panel with this server's MCP address; creating Café Novo opens cafe-novo and the panel goes away", async ({ open, page, base }) => {
  await open('#/');
  await expect(page.locator('.welcome')).toHaveCount(0);
  for (const b of ['checkout', 'docs-site']) expect((await api(base, `/api/boards/${b}/archive`, { archived: true }))[0]).toBe(200);
  await page.reload();
  await page.waitForSelector('.welcome');
  expect(await page.innerText('.welcome')).toContain(`${base}/mcp`);
  await page.fill('.wl-form input', 'Café Novo');
  await page.click('.wl-form button');
  await page.waitForSelector('#view[data-route="#/b/cafe-novo"]');
  expect((await api(base, '/api/b/cafe-novo'))[1].board.title).toBe('Café Novo');
  await page.goto(`${base}/#/`);
  await page.waitForSelector('.tile[data-board="cafe-novo"]');
  await expect(page.locator('.welcome')).toHaveCount(0);
});

test('a right click on a tile sets its group: Clientes moves it under that heading, Automatic puts it back under its folder', async ({ open, page, base }) => {
  await open('#/');
  await page.click('.tile[data-board="docs-site"]', { button: 'right' });
  await page.waitForSelector('#veil.on .dialog.group');
  await page.fill('#veil .dialog.group input', 'Clientes');
  await page.locator('#veil .dialog.group .acts button').nth(2).click();
  await page.waitForFunction("() => [...document.querySelectorAll('.grp')].some((g) => g.textContent === 'Clientes')");
  await expect(page.locator('.grp', { hasText: /^Clientes$/ })).toHaveCount(1);
  await expect.poll(async () => (await api(base, '/api/boards'))[1].find((r) => r.id === 'docs-site').group_label).toBe('Clientes');
  await page.click('.tile[data-board="docs-site"]', { button: 'right' });
  await page.waitForSelector('#veil.on .dialog.group');
  await page.locator('#veil .dialog.group .acts button').nth(1).click();
  await page.waitForFunction("() => [...document.querySelectorAll('.grp')].every((g) => g.textContent !== 'Clientes')");
  await expect.poll(async () => (await page.locator('.grp').allInnerTexts()).sort()).toEqual(['acme-checkout', 'acme-docs']);
});

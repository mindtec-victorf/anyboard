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

test('home shows Today first, a group per repository folder, and the archived board only after Show archived', async ({ open, page }) => {
  await open('#/');
  const tiles = await page.locator('.tile[data-board]').evaluateAll((els) => els.map((e) => e.dataset.board));
  await expect(page.locator('.tile').first()).toHaveAttribute('data-route', '#/hoje');
  expect(new Set(tiles)).toEqual(new Set(['checkout', 'docs-site']));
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
  await page.addInitScript(() => localStorage.setItem('devboard.view.foryou', 'board'));
  await open('#/for-you');
  const col = '.col[data-col="blocked"]';
  const before = await ids(page, `${col} .c`);
  expect(before).toHaveLength(2);
  await drag(page, `${col} .c[data-id="${before[1]}"]`, `${col} .c[data-id="${before[0]}"]`, 4);
  await page.waitForFunction(`() => document.querySelector('${col} .c').dataset.id === '${before[1]}'`);
  await expect.poll(async () => {
    const order = (await api(base, '/api/b/user'))[1].cards.map((c) => c.id);
    return order.indexOf(before[1]) < order.indexOf(before[0]);
  }).toBe(true);
  const src = (await api(base, '/api/b/checkout'))[1].cards.map((c) => c.id);
  expect(src).toEqual([...src].sort((x, y) => Number(x) - Number(y)));
});

test('dropping a card an agent holds on For you Done asks first; Cancel keeps it, Deliver moves it to done and ends the claim', async ({ open, page, base, home }) => {
  cli(home.env, 'claim', '4', '--board', 'checkout', '--as', 'codex-tests', '--sem-checklist', 'demo');
  await page.addInitScript(() => localStorage.setItem('devboard.view.foryou', 'board'));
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

test("with no active board the home says the space is ready and shows the empty state without For you; Connect Claude Code opens the three steps with the message to /setup, Copy copies it, the foot gives this server's MCP address, and the dialog turns connected when a board arrives", async ({ open, page, base }) => {
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await open('#/');
  await expect(page.locator('.welcome')).toHaveCount(0);
  for (const b of ['checkout', 'docs-site']) expect((await api(base, `/api/boards/${b}/archive`, { archived: true }))[0]).toBe(200);
  await page.reload();
  await page.waitForSelector('.welcome');
  await expect(page.locator('.home .hero p')).toHaveText('Your space is ready.');
  await expect(page.locator('.welcome h3')).toHaveText('Your boards will show up here');
  await expect(page.locator('.welcome .wl-mini')).toHaveCount(1);
  await expect(page.locator('.welcome .wl-later')).toHaveCount(0);
  await expect(page.locator('.tile.td')).toHaveCount(0);
  await expect(page.locator('.welcome .wl-form')).toBeHidden();
  await page.click('.welcome [data-connect]');
  await page.waitForSelector('#veil.on .dialog.cc');
  await expect(page.locator('#veil .cc-steps > li')).toHaveCount(3);
  const msg = await page.innerText('#veil .cc-msg q');
  expect(msg).toContain(`${base}/setup`);
  expect(await page.innerText('#veil .cc-wait')).toContain('Waiting for Claude Code');
  expect(await page.innerText('#veil .acts .l')).toContain(`${base}/mcp`);
  await page.click('#veil .cc-msg button');
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(msg);
  expect((await api(base, '/api/boards', { id: 'from-agent', title: 'From agent' }))[0]).toBe(201);
  await page.waitForSelector('#veil .cc-wait.ok', { timeout: 8000 });
  await expect(page.locator('#veil .cc-steps > li.done')).toHaveCount(3);
  await expect(page.locator('#veil .acts .btn')).toHaveText('Done');
  await page.click('#veil .acts .btn');
  await expect(page.locator('#veil.on')).toHaveCount(0);
});

test('the empty home creates a board in two clicks: Create a board shows the name field, Café Novo opens cafe-novo and the empty state goes away', async ({ open, page, base }) => {
  await open('#/');
  for (const b of ['checkout', 'docs-site']) expect((await api(base, `/api/boards/${b}/archive`, { archived: true }))[0]).toBe(200);
  await page.reload();
  await page.waitForSelector('.welcome');
  await page.click('.welcome [data-create]');
  await expect(page.locator('.welcome .wl-form input')).toBeFocused();
  await page.fill('.welcome .wl-form input', 'Café Novo');
  await page.click('.welcome .wl-form button');
  await page.waitForSelector('#view[data-route="#/b/cafe-novo"]');
  expect((await api(base, '/api/b/cafe-novo'))[1].board.title).toBe('Café Novo');
  await page.goto(`${base}/#/`);
  await page.waitForSelector('.tile[data-board="cafe-novo"]');
  await expect(page.locator('.welcome')).toHaveCount(0);
});

test('a right click on a tile moves it to a folder: a new Clientes, then back to the folder of its project', async ({ open, page, base }) => {
  await open('#/');
  await page.click('.tile[data-board="docs-site"]', { button: 'right' });
  await page.locator('#ctx-menu .mi', { hasText: 'New folder' }).click();
  await page.waitForSelector('#veil.on .dialog.group');
  await page.fill('#veil .dialog.group input', 'Clientes');
  await page.locator('#veil .dialog.group .acts button').nth(1).click();
  await page.waitForFunction("() => [...document.querySelectorAll('.grp')].some((g) => g.textContent === 'Clientes')");
  await expect(page.locator('.grp', { hasText: /^Clientes$/ })).toHaveCount(1);
  await expect.poll(async () => (await api(base, '/api/boards'))[1].find((r) => r.id === 'docs-site').group_label).toBe('Clientes');
  await page.click('.tile[data-board="docs-site"]', { button: 'right' });
  await page.locator('#ctx-menu .mi', { hasText: 'Back to the project folder' }).click();
  await page.waitForFunction("() => [...document.querySelectorAll('.grp')].every((g) => g.textContent !== 'Clientes')");
  await expect.poll(async () => (await page.locator('.grp').allInnerTexts()).sort()).toEqual(['acme-checkout', 'acme-docs']);
});

import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test, expect, api, cli, drag, quiet, seedHome, SETTLED } from '../fixtures.mjs';

/**
 * Returns card `id` of `board` as the API gives it.
 * @param {string} base
 * @param {string} id
 * @param {string} [board]
 * @returns {Promise<any>}
 */
const card = async (base, id, board = 'checkout') => (await api(base, `/api/b/${board}/cards/${id}`))[1];

/**
 * Returns the number of times the view has drawn itself.
 * @param {import('@playwright/test').Page} page
 * @returns {Promise<number>}
 */
const draws = (page) => page.evaluate("Number(document.getElementById('view').dataset.draws)");

/**
 * Presses the mouse on `src` and moves it over `dst` (at `dy` px from its top, or its middle), keeping the button down, and returns the gap open in the column under the pointer.
 * @param {import('@playwright/test').Page} page
 * @param {string} src
 * @param {string} dst
 * @param {number} [dy]
 * @returns {Promise<import('@playwright/test').Locator>}
 */
async function grab(page, src, dst, dy) {
  await page.waitForFunction(SETTLED);
  await page.locator(dst).scrollIntoViewIfNeeded();
  await page.waitForFunction(SETTLED);
  const a = await page.locator(src).boundingBox();
  await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2);
  await page.mouse.down();
  const b = await page.locator(dst).boundingBox();
  await page.mouse.move(b.x + 20, b.y + (dy ?? b.height / 2), { steps: 10 });
  const col = await page.locator(dst).evaluate((e) => e.closest('.col').dataset.col);
  for (let i = 0; i < 4 && !(await page.locator(`.col[data-col="${col}"].drop`).count()); i++) {
    const c = await page.locator(dst).boundingBox();
    await page.mouse.move(c.x + 20, c.y + (dy ?? c.height / 2), { steps: 3 });
  }
  return page.locator(`.col[data-col="${col}"] .cards > .slot:not(.shut)`);
}

test('columns are 365 px wide with 12 px gaps, cards are white with a 10 px radius, and the type is Inter', async ({ open, page }) => {
  await open('#/b/checkout');
  expect(await page.locator('#board .col').evaluateAll((els) => els.map((e) => e.getBoundingClientRect().width))).toEqual(Array(5).fill(365));
  expect(await page.locator('#board').evaluate((e) => getComputedStyle(e).columnGap)).toBe('12px');
  expect(await page.locator('#board .c').first().evaluate((e) => getComputedStyle(e).borderRadius)).toBe('10px');
  expect(await page.locator('body').evaluate((e) => getComputedStyle(e).fontFamily)).toContain('Inter');
});

test('dragging card 6 onto In progress moves it there; dragging another card above the first of that column puts it first with a rank', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await drag(page, '.c[data-id="6"]', '.col[data-col="doing"] .cards');
  await page.waitForSelector('.col[data-col="doing"] .c[data-id="6"]');
  await expect.poll(async () => (await card(base, '6')).column).toBe('doing');
  await quiet(page);
  const first = await page.locator('.col[data-col="doing"] .c').first().getAttribute('data-id');
  const other = first !== '7' ? '7' : '3';
  await drag(page, `.c[data-id="${other}"]`, `.col[data-col="doing"] .c[data-id="${first}"]`, 4);
  await page.waitForFunction(`document.querySelector('.col[data-col="doing"] .c').dataset.id === '${other}'`);
  await expect.poll(async () => (await card(base, other)).rank ?? null).not.toBeNull();
  expect((await card(base, other)).column).toBe('doing');
});

test('the filter field (focused by /) keeps only matching cards; an unknown key shows the error and keeps the board', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.keyboard.press('/');
  expect(await page.evaluate('document.activeElement.id')).toBe('filter');
  await page.keyboard.type('p:high');
  await expect(page.locator('#board .c')).toHaveCount(1);
  expect(await page.locator('#board .c').getAttribute('data-id')).toBe('3');
  await page.fill('#filter', 'foo:bar');
  await page.waitForSelector('.filter .err');
  expect(await page.innerText('.filter .err')).toContain("unknown filter 'foo'");
  await page.fill('#filter', '');
  await expect(page.locator('#board .c')).toHaveCount(7);
});

test('a claimed card has no pill and a live green dot; a card with a request is tinted with an amber dot; others show %, Done or To do', async ({ open, page }) => {
  await open('#/b/checkout');
  const pill = (id) => page.innerText(`.c[data-id="${id}"] .st`);
  await expect(page.locator('.c[data-id="3"] .st')).toHaveCount(0);
  await expect(page.locator('.c[data-id="3"] .dots i:nth-child(3).g.live')).toHaveCount(1);
  await expect(page.locator('.c.you[data-id="4"]')).toHaveCount(1);
  await expect(page.locator('.c[data-id="4"] .st')).toHaveCount(0);
  expect(await page.getAttribute('.c[data-id="4"] .dots i:nth-child(3)', 'aria-label')).toBe('State: Waiting for you');
  expect(await pill('2')).toBe('95%');
  expect(await pill('1')).toBe('Done');
  expect(await pill('6')).toBe('To do');
});

test('the line on top of a column and the stripe of a colored card are straight bands, cut by the rounded corners', async ({ open, page, base }) => {
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '5', changes: { color: '#e5484d' } }] });
  await open('#/b/checkout');
  await page.waitForFunction(SETTLED);
  const inspect = async (sel, prop, points) => {
    await page.locator(sel).scrollIntoViewIfNeeded();
    await page.waitForFunction(SETTLED);
    const png = await page.locator(sel).screenshot();
    const seen = await page.evaluate(async ([s, p, b64, pts]) => {
      const el = document.querySelector(s);
      const b = getComputedStyle(el, '::before');
      const paint = document.createElement('canvas').getContext('2d');
      paint.fillStyle = getComputedStyle(el).getPropertyValue(p).trim();
      paint.fillRect(0, 0, 1, 1);
      const img = new Image();
      img.src = 'data:image/png;base64,' + b64;
      await img.decode();
      const c = document.createElement('canvas');
      c.width = img.width;
      c.height = img.height;
      const g = c.getContext('2d');
      g.drawImage(img, 0, 0);
      const k = img.width / el.getBoundingClientRect().width;
      const want = [...paint.getImageData(0, 0, 1, 1).data].slice(0, 3);
      return {
        coversW: Math.abs(parseFloat(b.width) - el.offsetWidth),
        coversH: Math.abs(parseFloat(b.height) - el.offsetHeight),
        borders: [b.borderTopWidth, b.borderRightWidth, b.borderBottomWidth, b.borderLeftWidth],
        radius: b.borderRadius === getComputedStyle(el).borderRadius && b.borderRadius !== '0px',
        size: b.backgroundSize,
        repeat: b.backgroundRepeat,
        colors: JSON.stringify({ want, top: [0, 1, 2, 3, 4, 5].map((y) => [...g.getImageData(Math.floor(img.width / 2), y, 1, 1).data].slice(0, 3)), left: [0, 1, 2, 3, 4, 5].map((x) => [...g.getImageData(x, Math.floor(img.height / 2), 1, 1).data].slice(0, 3)), k, box: el.getBoundingClientRect() }),
        painted: pts.map(([x, y]) => [...g.getImageData(Math.floor(x * k), Math.floor(y * k), 1, 1).data].slice(0, 3).every((v, i) => Math.abs(v - want[i]) <= 3)),
      };
    }, [sel, prop, png.toString('base64'), points]);
    expect(seen.coversW, sel).toBeLessThanOrEqual(1);
    expect(seen.coversH, sel).toBeLessThanOrEqual(1);
    expect(seen.borders, sel).toEqual(['0px', '0px', '0px', '0px']);
    expect(seen.radius, sel).toBe(true);
    expect(seen.repeat, sel).toBe('no-repeat');
    return seen;
  };

  const col = await inspect('.col[data-col="doing"]', '--cc', [[180, 1.5], [10, 2], [1, 1]]);
  expect(col.size).toBe('100% 3px');
  expect(col.painted, `band on top, reaching the corner, trimmed by the curve: ${col.colors}`).toEqual([true, true, false]);

  const card = await inspect('.c.tint[data-id="5"]', '--ct', [[1.5, 70], [2, 10], [1, 1]]);
  expect(card.size).toBe('4px 100%');
  expect(card.painted, `stripe on the left, reaching the corner, trimmed by the curve: ${card.colors}`).toEqual([true, true, false]);
});

test('+ Add a card in In progress opens the card form; title, description, who and due go in; Enter creates card 8 in that column and opens it', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await page.click('.col[data-col="doing"] .add');
  const form = page.locator('.col[data-col="doing"] .addf.full');
  await expect(form.locator('.at')).toBeFocused();
  await page.keyboard.type('Refund flow');
  await form.locator('.ad').fill('Partial refunds first');
  await form.locator('.aw').click();
  await page.locator('#ctx-menu button.mi', { hasText: 'Agent' }).click();
  await form.locator('.ay').fill('03/10/2027');
  await form.locator('.ah').fill('14:30');
  await form.locator('.at').press('Enter');
  await page.waitForSelector('.col[data-col="doing"] .c[data-id="8"]');
  await expect.poll(async () => {
    const c = await card(base, '8');
    return [c.title, c.assignee, c.due];
  }).toEqual(['Refund flow', 'agent', '2027-03-10T14:30']);
  await expect(page.locator('#drawer h1.ttl')).toHaveText('Refund flow');
  await expect(page.locator('#drawer')).toContainText('Partial refunds first');
  expect(page.url()).toContain('#/b/checkout/c/8');
});

test('a redraw while a card is being typed keeps the form, its text and the caret, and the letters never become shortcuts', async ({ open, page, base }) => {
  await open('#/b/checkout');
  const redraw = async (next) => {
    const n = await draws(page);
    await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '6', changes: { next } }] });
    await page.waitForFunction(`Number(document.getElementById('view').dataset.draws) > ${n}`);
  };
  await page.click('.col[data-col="todo"] .add');
  const form = page.locator('.col[data-col="todo"] .addf.full');
  await page.keyboard.type('Refund ow');
  await page.keyboard.press('ArrowLeft');
  await page.keyboard.press('ArrowLeft');
  await redraw('one');
  await page.keyboard.type('fl');
  await expect(form.locator('.at')).toHaveValue('Refund flow');
  await form.locator('.ad').fill('Partial refunds');
  await redraw('two');
  await page.keyboard.type(' first');
  await expect(form.locator('.ad')).toHaveValue('Partial refunds first');
  await expect(page.locator('.addf')).toHaveCount(1);
  await page.keyboard.press('Enter');
  await expect(page.locator('.addf')).toHaveCount(0);
  await expect(page.locator('.col[data-col="todo"] .addr .add')).toBeVisible();
  await expect.poll(async () => {
    const c = await card(base, '8');
    return [c.title, c.md?.trim()];
  }).toEqual(['Refund flow', 'Partial refunds first']);
});

test('Link chosen in a ▾ menu opened before the redraw of the last card opens its form in the column on screen', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('.col[data-col="todo"] .addv');
  await page.locator('#ctx-menu.addm > button', { hasText: 'Divider' }).click();
  await page.keyboard.type('Visual identity');
  await page.keyboard.press('Enter');
  await page.waitForSelector('.col[data-col="todo"] .c.cdiv[data-id="8"]');
  await page.click('.col[data-col="todo"] .addv');
  await quiet(page);
  await page.locator('#ctx-menu.addm > button', { hasText: 'Link' }).click();
  await expect(page.locator('.col[data-col="todo"] .addf input').first()).toBeFocused();
});

test('the card form with only a title makes the card for the person; Esc brings the add row back', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await page.click('.col[data-col="todo"] .add');
  await page.keyboard.press('Escape');
  await expect(page.locator('.col[data-col="todo"] .addr .add')).toBeVisible();
  await page.click('.col[data-col="todo"] .add');
  await page.keyboard.type('Receipts');
  await page.locator('.col[data-col="todo"] .addf.full .ok').click();
  await page.waitForSelector('.col[data-col="todo"] .c[data-id="8"]');
  await expect.poll(async () => (await card(base, '8')).assignee).toBe('user');
});

test('the ▾ menu beside + Add a card, anchored under it, adds a divider and a link to To do; neither counts in the column, and a click on the link opens its address', async ({ open, page, base }) => {
  await open('#/b/checkout');
  const count = () => page.locator('.col[data-col="todo"] .ch .n').textContent();
  const before = await count();
  await page.click('.col[data-col="todo"] .addv');
  const menu = page.locator('#ctx-menu.addm');
  const [btn, box] = [await page.locator('.col[data-col="todo"] .addv').boundingBox(), await menu.boundingBox()];
  expect(Math.abs(box.x - btn.x) < 2 && box.y >= btn.y + btn.height, 'the menu opens under its button').toBe(true);
  await expect(menu.locator(':scope > .mi .mi-l, :scope > .sub > .mi .mi-l')).toHaveText(['Dividersplits the column into groups', 'Linkopens a site or a file', 'Import from another boardbrings cards from this app']);
  await menu.locator('button', { hasText: 'Divider' }).click();
  await page.keyboard.type('Visual identity');
  await page.keyboard.press('Enter');
  await page.waitForSelector('.col[data-col="todo"] .c.cdiv[data-id="8"]');
  await page.click('.col[data-col="todo"] .addv');
  await page.locator('#ctx-menu.addm > button', { hasText: 'Link' }).click();
  await page.keyboard.type('drive.google.com/campaign');
  await page.keyboard.press('Tab');
  await page.keyboard.type('Campaign folder');
  await page.keyboard.press('Enter');
  const link = page.locator('.col[data-col="todo"] .c.clink[data-id="9"]');
  await expect(link).toContainText('Campaign folderdrive.google.com');
  await expect.poll(async () => [(await card(base, '8')).kind, (await card(base, '9')).kind, (await card(base, '9')).url]).toEqual(['divider', 'link', 'https://drive.google.com/campaign']);
  expect(await count()).toBe(before);
  await page.context().route('https://drive.google.com/**', (r) => r.fulfill({ body: 'ok' }));
  const [tab] = await Promise.all([page.context().waitForEvent('page'), link.click()]);
  await expect.poll(() => tab.url()).toBe('https://drive.google.com/campaign');
  await tab.close();
});

test('the ··· menu of To do moves every card of the column to Final touches', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await page.click('.col[data-col="todo"] .dots');
  await page.locator('#ctx-menu button', { hasText: 'Final touches' }).click();
  await page.waitForFunction(`!document.querySelector('.col[data-col="todo"] .c')`);
  await expect.poll(async () => [(await card(base, '5')).column, (await card(base, '6')).column]).toEqual(['final', 'final']);
});

test('the ··· menu of a column lists Collapse column (only for you), Rename column, Ideas and future and Archive column, then Column color with six swatches, then Move all to… last; Rename column renames it in place and it stays after a reload', async ({ open, page, base, home }) => {
  cli(home.env, 'column', 'review', '--title', 'Review', '--status', 'final', '--after', 'doing', '--board', 'checkout');
  await open('#/b/checkout');
  await page.click('.col[data-col="review"] .dots');
  const menu = page.locator('#ctx-menu');
  const seq = await menu.evaluate((m) => [...m.children].map((c) => (c.matches('.mh') ? `# ${c.textContent}` : c.matches('.sws') ? `sw${c.children.length}` : c.matches('hr') ? '-' : c.querySelector('.mi-l').firstChild.textContent)));
  expect(seq.slice(0, 10)).toEqual(['Collapse column', 'Rename column', 'Ideas and future', 'Archive column', '-', '# Column color', 'sw6', '-', '# Move all to…', 'To do']);
  await expect(menu.locator('.mi', { hasText: 'Collapse column' }).locator('small')).toHaveText('only for you');
  await menu.locator('.mi', { hasText: 'Rename column' }).click();
  await expect(menu).toHaveCount(0);
  const field = page.locator('.col[data-col="review"] .ch input');
  await expect(field).toBeFocused();
  await expect(field).toHaveValue('Review');
  await field.press('Escape');
  await expect(page.locator('.col[data-col="review"] .ch .cn')).toHaveText('Review');
  await page.click('.col[data-col="review"] .dots');
  await menu.locator('.mi', { hasText: 'Rename column' }).click();
  await field.fill('QA');
  await field.press('Enter');
  await expect(page.locator('.col[data-col="review"] .ch .cn')).toHaveText('QA');
  await expect.poll(async () => (await api(base, '/api/b/checkout'))[1].board.lanes.find((l) => l.key === 'review').title).toBe('QA');
  await page.reload();
  await expect(page.locator('.col[data-col="review"] .ch .cn')).toHaveText('QA');
});

test('For you is read only: its columns have no ··· menu, so neither Rename column nor Archive column', async ({ open, page }) => {
  await page.addInitScript(() => localStorage.setItem('devboard.view.foryou', 'board'));
  await open('#/for-you');
  await expect(page.locator('.col')).not.toHaveCount(0);
  await expect(page.locator('.col .ch .dots')).toHaveCount(0);
});

test('a live update closes the open column menu, and a click on the page afterwards raises no error', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await page.click('.col[data-col="todo"] .dots');
  await expect(page.locator('#ctx-menu')).toBeVisible();
  const n = await draws(page);
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '5', changes: { next: 'redraw' } }] });
  await page.waitForFunction(`Number(document.getElementById('view').dataset.draws) > ${n}`);
  await expect(page.locator('#ctx-menu')).toHaveCount(0);
  await page.mouse.click(700, 650);
  await page.mouse.click(700, 650);
});

test('a live update redraws the board without moving its sideways scroll', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await page.evaluate("document.getElementById('board').scrollLeft = 300");
  const left = await page.evaluate("document.getElementById('board').scrollLeft");
  const n = await draws(page);
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '5', changes: { next: 'redraw' } }] });
  await page.waitForFunction(`Number(document.getElementById('view').dataset.draws) > ${n}`);
  expect(await page.evaluate("document.getElementById('board').scrollLeft")).toBe(left);
});

test("the claimed card 3 shows claude-main's avatar with the Claude logo and the working ring, its overdue date in red and, at 33h of ~30h, a red time bar; card 4 stacks the asking agent and you", async ({ open, page, base }) => {
  await open('#/b/checkout');
  expect(await page.getAttribute('.c[data-id="3"] .avs > :first-child .av', 'aria-label')).toBe('claude-main · Working');
  await expect(page.locator('.c[data-id="3"] .avs > :first-child .av.brand svg path')).toHaveCount(1);
  await expect(page.locator('.c[data-id="3"] .avs > .held')).toHaveCount(1);
  expect(await page.innerText('.c[data-id="3"] .rdue.r')).toContain('d late');
  expect(await page.locator('.c[data-id="4"] .avs .av').evaluateAll((es) => es.map((e) => e.getAttribute('aria-label')))).toEqual(['claude-main', 'you']);
  const n = await draws(page);
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '3', changes: { spent: '33h' } }] });
  await page.waitForFunction(`Number(document.getElementById('view').dataset.draws) > ${n}`);
  expect(await page.getAttribute('.c[data-id="3"] .tline.over', 'aria-label')).toBe('Spent 33h of ~30h estimated · 110%');
});

test('a board with more than 150 cards gets the big class, its cards use content-visibility auto, and a card far down still opens; the demo board stays without it', async ({ open, page, base, home }) => {
  await open('#/b/checkout');
  await expect(page.locator('#board.big')).toHaveCount(0);
  cli(home.env, 'init', 'huge', '--title', 'Huge');
  const spec = join(home.tmp, 'huge.json');
  writeFileSync(spec, JSON.stringify({ board: 'huge', ops: Array.from({ length: 160 }, (_, i) => ({ op: 'add', card: String(i + 1), title: `Card ${i + 1}` })) }));
  cli(home.env, 'apply', spec, '--board', 'huge');
  await page.goto(`${base}/#/b/huge`);
  await page.waitForSelector('#view[data-route="#/b/huge"] #board.big');
  await expect.poll(() => page.locator('.c[data-id="160"]').evaluate((e) => getComputedStyle(e).contentVisibility)).toBe('auto');
  await page.locator('.c[data-id="160"]').click();
  await page.waitForSelector('#drawer.on');
});

test("a board's own columns show in its order and names, a card moved to the manual column sits there, and a subtask links to its parent, which counts its subtasks", async ({ open, page, home }) => {
  const env = home.env;
  cli(env, 'column', 'later', '--title', 'After the MVP', '--status', 'todo', '--first', '--board', 'checkout');
  cli(env, 'column', 'review', '--title', 'Review', '--status', 'final', '--default', '--after', 'doing', '--board', 'checkout');
  cli(env, 'move', '5', 'later', '--board', 'checkout');
  cli(env, 'set', '6', '--parent', '5', '--board', 'checkout');
  await open('#/b/checkout');
  await page.waitForSelector('section.col[data-col="later"] .c[data-id="5"]');
  expect((await page.locator('section.col .ch').allInnerTexts()).map((c) => c.split('\n')[0]).slice(0, 2)).toEqual(['After the MVP', 'To do']);
  expect(await page.locator('section.col[data-col="review"] .ch').innerText()).toMatch(/^Review/);
  expect(await page.locator('.c[data-id="5"] .subs').innerText()).toContain('1');
  await page.click('.c[data-id="6"]');
  await page.waitForSelector('#drawer.on .chip.par');
  await page.click('#drawer .chip.par');
  await page.waitForSelector('#drawer.on .subs a');
  await expect(page.locator('#drawer .chip.colm .cv')).toContainText('After the MVP');
});

test('drag card 6 to Final at 1440px', async ({ open, page, base }) => {
  await page.setViewportSize({ width: 1440, height: 1000 });
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '6', items: ['still open'] }] });
  await open('#/b/checkout');
  const gap = await grab(page, '.c[data-id="6"]', '.col[data-col="final"] .cards');
  await expect(gap).toHaveCount(1);
  await page.waitForFunction(SETTLED);
  await page.mouse.up();
  await expect(page.locator('#toast')).toContainText('Moved to Final touches, with checklist items still open.');
  await expect.poll(async () => (await card(base, '6')).column).toBe('final');
  await expect(page.locator('#board .slot')).toHaveCount(0);
});

test('dragging opens a gap where the card will land', async ({ open, page, base }) => {
  await open('#/b/checkout');
  const first = await page.locator('.col[data-col="doing"] .cards > .c').first().getAttribute('data-id');
  const h = (await page.locator('.c[data-id="6"]').boundingBox()).height;
  const gap = await grab(page, '.c[data-id="6"]', `.col[data-col="doing"] .c[data-id="${first}"]`, 4);
  await expect(gap).toHaveCount(1);
  await expect.poll(() => gap.evaluate((e) => e.nextElementSibling?.dataset.id)).toBe(first);
  await expect.poll(async () => Math.round((await gap.boundingBox())?.height ?? 0)).toBe(Math.round(h));
  await page.mouse.up();
  await page.waitForFunction(`document.querySelector('.col[data-col="doing"] .c')?.dataset.id === '6'`);
  await expect.poll(async () => (await card(base, '6')).column).toBe('doing');
  await expect(page.locator('#board .slot')).toHaveCount(0);
});

test('the whole card follows the pointer, its old place stays marked, and Esc puts it back', async ({ open, page, base }) => {
  await open('#/b/checkout');
  const src = page.locator('#board .c[data-id="6"]');
  const [box, from] = [await src.boundingBox(), await src.evaluate((e) => e.closest('.col').dataset.col)];
  await grab(page, '.c[data-id="6"]', '.col[data-col="doing"] .cards');
  await page.mouse.move(700, 420, { steps: 3 });
  const fly = page.locator('body > .fly');
  await expect(fly).toHaveCount(1);
  await expect.poll(async () => {
    const b = await fly.boundingBox();
    return Math.max(Math.abs(b.x + b.width / 2 - 700), Math.abs(b.y + b.height / 2 - 420), Math.abs(b.width - box.width));
  }).toBeLessThan(2);
  expect(await fly.locator('.c').evaluate((e) => {
    const st = getComputedStyle(e);
    return [st.opacity, st.backgroundColor.startsWith('rgb('), st.transform !== 'none', getComputedStyle(e.parentElement).pointerEvents];
  })).toEqual(['1', true, true, 'none']);
  await expect(page.locator(`.col[data-col="${from}"] .hole`)).toHaveCount(1);
  await page.keyboard.press('Escape');
  await expect(fly).toHaveCount(0);
  await expect(page.locator('#board :is(.slot, .hole)')).toHaveCount(0);
  await page.mouse.up();
  await expect(src).toBeVisible();
  expect((await card(base, '6')).column).toBe(from);
});

test('with reduced motion the card in hand is not tilted, and a drop takes it off the page', async ({ open, page, base }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await open('#/b/checkout');
  await grab(page, '.c[data-id="6"]', '.col[data-col="doing"] .cards');
  expect(await page.locator('.fly > .c').evaluate((e) => getComputedStyle(e).transform)).toBe('none');
  await page.mouse.up();
  await expect(page.locator('.fly')).toHaveCount(0);
  await expect(page.locator('#board .hole')).toHaveCount(0);
  await expect.poll(async () => (await card(base, '6')).column).toBe('doing');
});

test('reduced motion turns the animations off', async ({ open, page }) => {
  await open('#/b/checkout');
  /** @returns {Promise<{dur: string, step: string, drawer: string[], col: string}>} */
  const motion = () => page.evaluate(() => {
    const root = getComputedStyle(document.documentElement);
    return {
      dur: root.getPropertyValue('--dur').trim(),
      step: root.getPropertyValue('--step').trim(),
      drawer: getComputedStyle(document.getElementById('drawer')).transitionDuration.split(', '),
      col: getComputedStyle(document.querySelector('#board .col')).animationName,
    };
  });
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  const on = await motion();
  expect([on.dur, on.step]).toEqual(['220ms', '25ms']);
  expect(on.drawer.some((d) => parseFloat(d) > 0)).toBe(true);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  const off = await motion();
  expect([off.dur, off.step]).toEqual(['0ms', '0ms']);
  expect(off.drawer.every((d) => parseFloat(d) === 0)).toBe(true);
  expect(off.col).toBe('none');
});

test('My deadlines rows come in with the cascade', async ({ home, open, page }) => {
  for (const id of ['5', '6', '7']) cli(home.env, 'set', id, '--due', `2099-01-0${id}`, '--board', 'checkout');
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await open('#/prazos');
  const rows = await page.locator('#prazos.enter .pz-g.later + .pz-l .pz-r').evaluateAll((els) => els.map((e) => {
    const st = getComputedStyle(e);
    return [st.animationName, st.animationDuration, st.animationDelay];
  }));
  expect(rows.slice(0, 3).map((r) => r.slice(0, 2))).toEqual(Array(3).fill(['up', '0.32s']));
  const at = rows.slice(0, 3).map((r) => parseFloat(r[2]));
  expect([at[1] - at[0], at[2] - at[1]].map((x) => Math.round(x * 1000))).toEqual([35, 35]);
});

test('the avatar of an agent that claimed a card from a session leads back to it: a click opens the session menu instead of the card', async ({ open, page, home }) => {
  cli({ ...home.env, DEVBOARD_SESSION: 'e2e-session', CLAUDE_CODE_HOST_SESSION_ID: 'local_e2e' }, 'claim', '7', '--board', 'checkout', '--as', 'claude-e2e', '--sem-checklist', 'demo');
  await open('#/b/checkout');
  expect(await page.getAttribute('.c[data-id="7"] .held.back', 'data-tip')).toContain('Back to the session');
  await page.locator('.c[data-id="7"] .held.back').click();
  await page.waitForSelector('.menu.sess');
  expect(await page.innerText('.menu.sess')).toContain('Open in the Claude app');
  await expect(page.locator('#drawer.on')).toHaveCount(0);
});

test('the right-click menu of a card shows Enter on Open and Ctrl L on Copy link, a Move to flyout with a colored dot per column that ends with Other board…; Ctrl+L closes the menu', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.locator('.c[data-id="3"]').click({ button: 'right' });
  const menu = page.locator('#ctx-menu.cardm');
  await expect(menu.locator('.mi-k')).toHaveText(['Enter', 'Ctrl L']);
  await menu.locator('.has-sub', { hasText: 'Move to' }).hover();
  await expect(page.locator('#ctx-menu .fly .mi-d').first()).toBeVisible();
  await expect(page.locator('#ctx-menu .fly', { hasText: 'Move to' }).locator('.mi-l').last()).toHaveText('Other board…');
  await page.keyboard.press('Control+l');
  await expect(page.locator('#ctx-menu')).toHaveCount(0);
});

test('Move to › Other board… lists the other open boards and moves the card there with its text, leaving its board', async ({ open, page, base }) => {
  await open('#/b/checkout');
  const before = (await api(base, '/api/b/checkout/cards/2'))[1];
  await page.locator('.c[data-id="2"]').click({ button: 'right' });
  await page.locator('#ctx-menu.cardm .has-sub', { hasText: 'Move to' }).hover();
  await page.locator('#ctx-menu .fly .mi', { hasText: 'Other board…' }).first().click();
  await expect(page.locator('#ctx-menu .mh')).toHaveText('Move to another board');
  await expect(page.locator('#ctx-menu .mi .mi-l')).toHaveText(['Docs site refresh']);
  await page.locator('#ctx-menu .mi', { hasText: 'Docs site refresh' }).click();
  await expect(page.locator('#toast')).toContainText('#2 went to Docs site refresh');
  await expect(page.locator('.c[data-id="2"]')).toHaveCount(0);
  const moved = (await api(base, '/api/b/docs-site'))[1].cards.find((c) => c.title === before.title);
  expect((await api(base, `/api/b/docs-site/cards/${moved.id}`))[1].md).toBe(before.md);
});

const ptTest = test.extend({
  home: async ({}, use) => {
    const h = seedHome();
    h.env.DEVBOARD_LANG = 'pt-BR';
    await use(h);
  },
});

ptTest('the due date is typed as dd/mm/yyyy in pt-BR', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await page.click('.col[data-col="doing"] .add');
  const form = page.locator('.col[data-col="doing"] .addf.full');
  await form.locator('.at').fill('Prazo em português');
  await form.locator('.ay').fill('16/12/2026');
  await expect(form.locator('.ay')).toHaveValue('16/12/2026');
  await form.locator('.at').press('Enter');
  await page.waitForSelector('.col[data-col="doing"] .c[data-id="8"]');
  await expect.poll(async () => (await card(base, '8')).due).toBe('2026-12-16');
});

test('the priority chip opens its menu on the first click', async ({ open, page }) => {
  await open('#/b/checkout/c/5');
  await page.locator('#drawer .chips button.pv-dd[title$="Priority"]').click();
  await expect(page.locator('#ctx-menu')).toBeVisible();
});

test('the assignee never wraps', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('.col[data-col="doing"] .add');
  const chip = page.locator('.col[data-col="doing"] .addf.full .chip.for');
  const one = (await chip.boundingBox()).height;
  await page.locator('.col[data-col="doing"] .addf.full .aw').click();
  await page.locator('#ctx-menu button.mi', { hasText: 'Agent' }).click();
  await expect(chip.locator('svg use').first()).toHaveAttribute('href', '#i-bot');
  expect((await chip.boundingBox()).height).toBeCloseTo(one, 0);
  expect(await chip.evaluate((c) => getComputedStyle(c).whiteSpace)).toBe('nowrap');
  await expect(chip.locator('.cv')).toHaveText('Agent');
});

test('the composer has no native select', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('.col[data-col="doing"] .add');
  const form = page.locator('.col[data-col="doing"] .addf.full');
  await expect(form.locator('.at')).toBeFocused();
  await expect(form.locator('select')).toHaveCount(0);
  await expect(form.locator('button.pv-dd')).toHaveCount(2);
});

test('a dropdown opens the page menu', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('.col[data-col="doing"] .add');
  const form = page.locator('.col[data-col="doing"] .addf.full');
  await form.locator('.ap').click();
  await expect(page.locator('#ctx-menu')).toBeVisible();
  expect(await page.locator('#ctx-menu button.mi').allInnerTexts()).toEqual(['High', 'Medium', 'Low', 'None']);
  await page.locator('#ctx-menu button.mi', { hasText: 'Medium' }).click();
  await expect(page.locator('#ctx-menu')).toHaveCount(0);
  await expect(form.locator('.ap')).toHaveAttribute('value', '2');
  await expect(form.locator('.ap .pr.medium')).toBeVisible();
});

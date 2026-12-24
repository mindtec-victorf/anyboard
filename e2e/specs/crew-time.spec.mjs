import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test, expect, api, cli, quiet, SETTLED } from '../fixtures.mjs';

const BOARD = ['--board', 'checkout'];

/**
 * Adds card `id` of the checkout board, in progress, with the checklist items Pay, Test, Write and Ship.
 * @param {{ env: Record<string, string> }} home
 * @param {string} id
 */
function shared(home, id) {
  cli(home.env, 'add', id, '--title', `Shared ${id}`, '--estimate', '4h', ...BOARD);
  cli(home.env, 'set', id, '--item', 'Pay', '--item', 'Test', '--item', 'Write', '--item', 'Ship', ...BOARD);
  cli(home.env, 'move', id, 'doing', ...BOARD);
}

/**
 * Has each agent claim the checklist item of its place in the list (the first agent item 1, and so on).
 * @param {{ env: Record<string, string> }} home
 * @param {string} id
 * @param {string[]} agents
 */
function divide(home, id, agents) {
  agents.forEach((a, i) => cli(home.env, 'claim', id, '--item', String(i + 1), '--as', a, ...BOARD));
}

/**
 * Returns the place and size in the layout, [left, top, width, height], of every card of the column In progress, by card id; the small lift of the card under the pointer does not count.
 * @param {import('@playwright/test').Page} page
 * @returns {Promise<Record<string, unknown>>}
 */
const places = (page) => page.locator('.col[data-col="doing"] .c').evaluateAll((l) => Object.fromEntries(l.map((e) => [e.dataset.id, [e.offsetLeft, e.offsetTop, e.offsetWidth, e.offsetHeight]])));

test('opening and closing the time tip and the agents tip moves no card, and each tip floats over them', async ({ open, page, home }) => {
  for (const id of ['90', '91']) shared(home, id);
  divide(home, '90', ['claude-a', 'codex-b']);
  cli(home.env, 'time', 'add', '90', '1h30', ...BOARD);
  await open('#/b/checkout');
  await page.waitForFunction(SETTLED);
  const before = await places(page);
  await page.evaluate(() => {
    globalThis.seen = [];
    for (const k of ['pointerover', 'scroll', 'pointerdown']) document.addEventListener(k, (e) => globalThis.seen.push(`${Math.round(performance.now())} ${k} ${e.target.nodeName}.${e.target.getAttribute?.('class')} ${e.clientX},${e.clientY}`), true);
  });
  for (const [target, says] of [['.tline', '1h30'], ['.avs > .held', 'Item 1: Pay']]) {
    await page.locator(`.c[data-id="90"] ${target}`).first().hover();
    await expect(page.locator('.tip')).toBeVisible().catch(async () => { throw new Error(`${target}: ${(await page.evaluate(() => globalThis.seen)).join(' | ')}`); });
    await expect(page.locator('.tip')).toContainText(says);
    expect(await page.locator('.tip').evaluate((e) => getComputedStyle(e).position)).toBe('fixed');
    expect(await places(page)).toEqual(before);
    await page.mouse.move(2, 2);
    await expect(page.locator('.tip')).toBeHidden();
    expect(await places(page)).toEqual(before);
  }
});

test('a card with four agents shows two of them and +2, and its line says how many are working', async ({ open, page, home }) => {
  shared(home, '90');
  divide(home, '90', ['claude-a', 'codex-b', 'gemini-c', 'cursor-d']);
  await open('#/b/checkout');
  const card = page.locator('.c[data-id="90"]');
  await expect(card.locator('.avs > *')).toHaveCount(3);
  await expect(card.locator('.avs .av.pl')).toHaveText('+2');
  await expect(card.locator('.rwho')).toHaveText('4 agents working');
  await card.locator('.avs .av.pl').hover();
  await expect(page.locator('.tip')).toContainText('Item 4: Ship');
});

test('the open card says who has each item and which are free, and Release ends the claim of one agent at once', async ({ open, page, base, home }) => {
  shared(home, '90');
  divide(home, '90', ['claude-a', 'codex-b']);
  await open('#/b/checkout/c/90');
  await expect(page.locator('#drawer .own')).toHaveText([/claude-a/, /codex-b/, 'Free', 'Free']);
  await page.locator('#drawer button.chip', { hasText: '2 agents' }).click();
  const panel = page.locator('#drawer .pop.crew');
  await expect(panel.locator('li')).toHaveCount(2);
  await panel.locator('li', { hasText: 'codex-b' }).getByRole('button', { name: 'Release' }).click();
  await expect(panel.locator('li')).toHaveCount(1);
  await expect(page.locator('#drawer .own')).toHaveText([/claude-a/, 'Free', 'Free', 'Free']);
  await expect.poll(async () => (await api(base, '/api/b/checkout/claims'))[1].filter((c) => c.card === '90').map((c) => c.agent)).toEqual(['claude-a']);
});

test('time typed in the panel shows on the card and on the board with the same total, and Escape closes the form, then the panel', async ({ open, page, base, home }) => {
  shared(home, '90');
  await open('#/b/checkout/c/90');
  await page.locator('#drawer .popw button.chip', { hasText: 'Spent' }).click();
  const panel = page.locator('#drawer .pop.time');
  await panel.getByRole('button', { name: 'Add time' }).click();
  await panel.locator('input[name="length"]').fill('1h30');
  await panel.locator('input[name="note"]').fill('review');
  await panel.locator('input[name="note"]').press('Enter');
  await expect(panel.locator('.tr')).toContainText(['review']);
  await expect(panel.locator('.tmh b')).toHaveText('1h30');
  await expect(page.locator('.c[data-id="90"] .tline')).toHaveAttribute('aria-label', 'Spent 1h30 of 4h estimated · 38%');
  await quiet(page);
  expect((await api(base, '/api/b/checkout/cards/90'))[1].time).toEqual({ measured: 0, typed: 5400 });
  await panel.getByRole('button', { name: 'Add time' }).click();
  await page.keyboard.press('Escape');
  await expect(panel.locator('.fx')).toHaveCount(0);
  await expect(panel).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0);
  await expect(page.locator('#drawer.on')).toHaveCount(1);
});

test('time the server refuses goes away with a notice, and the form comes back with what was typed', async ({ open, page, home }) => {
  shared(home, '90');
  await open('#/b/checkout/c/90');
  await page.locator('#drawer .popw button.chip', { hasText: 'Spent' }).click();
  const panel = page.locator('#drawer .pop.time');
  await panel.getByRole('button', { name: 'Add time' }).click();
  await panel.locator('input[name="length"]').fill('2h');
  await page.route('**/api/ops', (r) => r.fulfill({ status: 400, contentType: 'application/json', body: JSON.stringify({ error: 'refused' }) }));
  await panel.getByRole('button', { name: 'Save' }).click();
  await expect(panel.locator('input[name="length"]')).toHaveValue('2h');
  await expect(panel.locator('.tr')).toHaveCount(0);
  await expect(page.locator('.c[data-id="90"] .tline')).toHaveAttribute('aria-label', 'Estimate 4h · nothing spent yet');
});

test('a measure of another program counts instead of the agents, can be corrected keeping the original, and the correction can be undone', async ({ open, page, home }) => {
  shared(home, '90');
  const file = join(home.tmp, 'time.jsonl');
  writeFileSync(file, `${JSON.stringify({ board: 'checkout', card: '90', day: '2026-12-22', seconds: 7200, how: 'measured', source: 'tracker', id: 'e1' })}\n`);
  cli(home.env, 'time', 'import', file);
  await open('#/b/checkout/c/90');
  await page.locator('#drawer .popw button.chip', { hasText: 'Spent' }).click();
  const panel = page.locator('#drawer .pop.time');
  await panel.getByRole('button', { name: 'Correct', exact: true }).click();
  await panel.locator('input[name="length"]').fill('1h');
  await expect(panel.locator('.fxh')).toHaveText('The measure of 2h is kept. The total goes from 2h to 1h.');
  await panel.getByRole('button', { name: 'Save' }).click();
  await expect(panel.locator('.tr s')).toHaveText('2h');
  await expect(panel.locator('.tmh b')).toHaveText('1h');
  await panel.getByRole('button', { name: 'Undo the correction' }).click();
  await expect(panel.locator('.tmh b')).toHaveText('2h');
  await expect(panel.locator('.tr s')).toHaveCount(0);
});

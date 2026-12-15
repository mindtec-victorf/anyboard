import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test, expect, api, cli } from '../fixtures.mjs';

test('the ··· menu archives the Review column with its card, right-click archives card 6, and Archived in the top bar restores both', async ({ open, page, base, home }) => {
  cli(home.env, 'column', 'review', '--title', 'Review', '--status', 'final', '--after', 'doing', '--board', 'checkout');
  cli(home.env, 'move', '5', 'review', '--board', 'checkout');
  await open('#/b/checkout');

  await page.click('.col[data-col="todo"] .dots');
  await expect(page.locator('#ctx-menu button', { hasText: 'Archive column' })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await page.click('.col[data-col="review"] .dots');
  await expect(page.locator('#ctx-menu > .mi').nth(2)).toHaveText(/Archive column\s*leaves the board with its 1 cards/);
  await page.locator('#ctx-menu button', { hasText: 'Archive column' }).click();
  await page.waitForFunction(`() => !document.querySelector('.col[data-col="review"]') && !document.querySelector('.c[data-id="5"]')`);
  await expect(page.locator('#toast')).toHaveText('Column Review archived. Restore it from Archived.');

  await page.click('.c[data-id="6"]', { button: 'right' });
  await page.locator('#ctx-menu button', { hasText: 'Archive' }).click();
  await expect.poll(async () => {
    const [, a] = await api(base, '/api/b/checkout/archived');
    return [a.columns.map((c) => c.key), a.cards.map((c) => c.id)];
  }).toEqual([['review'], ['5', '6']]);
  await expect(page.locator('.c[data-id="6"]')).toHaveCount(0);

  await page.click('#tb-arch');
  const panel = page.locator('#arch');
  await expect(panel.locator('.r')).toHaveCount(2);
  await expect(panel.locator('.r').first()).toContainText('Review');
  await expect(panel.locator('.r').first()).toContainText('column · 1 cards');
  await expect(panel.locator('.r').nth(1)).toContainText('#6');
  await panel.locator('.r', { hasText: 'Review' }).getByRole('button', { name: 'Restore' }).click();
  await page.waitForSelector('.col[data-col="review"] .c[data-id="5"]');
  await expect(panel.locator('.r')).toHaveCount(1);
  await panel.locator('.r', { hasText: '#6' }).getByRole('button', { name: 'Restore' }).click();
  await page.waitForSelector('.c[data-id="6"]');
  await expect(panel.locator('.empty')).toHaveText('Nothing archived on this board.');
  await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0);
});

test('a deleted message and a removed file of card 4 wait in the Archived section of its Files tab, and Restore brings each back', async ({ open, page, base, home }) => {
  const note = join(home.tmp, 'brief.md');
  writeFileSync(note, '# Brief\n');
  cli(home.env, 'attach', '4', note, '--board', 'checkout');
  expect((await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'message', card: '4', text: 'Ship on Friday?' }] }))[0]).toBe(200);
  const n = (await api(base, '/api/b/checkout/cards/4'))[1].messages.at(-1).n;
  expect((await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'unsay', card: '4', n }, { op: 'detach', card: '4', name: 'brief.md' }] }))[0]).toBe(200);
  await open('#/b/checkout/c/4');
  await page.waitForSelector('#drawer.on');
  await expect(page.locator('#drawer .tabs button[data-tab="archived"]')).toHaveCount(0);
  await page.click('#drawer .tabs button[data-tab="files"]');
  const rows = page.locator('#drawer .fs', { hasText: 'Archived' }).locator('.fr');
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText('Ship on Friday?');
  await expect(rows.nth(1)).toContainText('brief.md');
  await rows.first().locator('.rs').click();
  await expect(page.locator('#toast')).toHaveText(`Message ${n} is back on the card`);
  await expect(rows).toHaveCount(1);
  await rows.first().locator('.rs').click();
  await expect(page.locator('#toast')).toHaveText('brief.md is back on the card');
  await expect(page.locator('#drawer .fs', { hasText: 'Archived' })).toHaveCount(0);
  const c = (await api(base, '/api/b/checkout/cards/4'))[1];
  expect([c.messages.some((m) => m.n === n), c.files.map((f) => f.name)]).toEqual([true, ['brief.md']]);
});

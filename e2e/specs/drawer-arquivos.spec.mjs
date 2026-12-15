import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test, expect, api, cli } from '../fixtures.mjs';

test('the Files tab lists attached files, files sent in a comment and archived subcards, counts them all and restores the subcard', async ({ open, page, base, home }) => {
  const doc = join(home.tmp, 'plan.pdf');
  const pic = join(home.tmp, 'shot.png');
  writeFileSync(doc, 'pdf');
  writeFileSync(pic, 'png');
  cli(home.env, 'attach', '3', doc, '--board', 'checkout');
  cli(home.env, 'attach', '3', pic, '--board', 'checkout');
  expect((await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'message', card: '3', text: 'Look: ![shot.png](/api/b/checkout/cards/3/files/shot.png)' }] }))[0]).toBe(200);
  expect((await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'add', card: '8', title: 'Score API' }, { op: 'set', card: '8', changes: { parent: '3' } }] }))[0]).toBe(200);
  expect((await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '8', changes: { archived: true } }] }))[0]).toBe(200);
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on');
  await page.click('#drawer .tabs button[data-tab="files"]');
  const sec = (name) => page.locator('#drawer .fs', { hasText: name });
  await expect(sec('Attached').locator('.fr')).toHaveCount(2);
  await expect(sec('Attached')).toContainText('fraud-checks-prd.md');
  await expect(sec('Attached')).toContainText('plan.pdf');
  await expect(sec('Attached')).not.toContainText('shot.png');
  await expect(sec('Sent in the conversation').locator('.fr')).toContainText('shot.png');
  await expect(sec('Archived').locator('.fr')).toContainText('#8');
  await expect(page.locator('#drawer .tabs button[data-tab="files"] .k')).toHaveText('4');
  await sec('Archived').locator('.rs').click();
  await expect(sec('Archived')).toHaveCount(0);
  expect((await api(base, '/api/b/checkout/cards/8'))[1].archived).toBeFalsy();
});

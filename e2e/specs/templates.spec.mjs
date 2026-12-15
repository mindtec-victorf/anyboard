import { test, expect, api } from '../fixtures.mjs';

/**
 * Returns [id, column] of every card of `board` as the API gives them.
 * @param {string} base
 * @param {string} board
 * @returns {Promise<string[][]>}
 */
const placed = async (base, board) => (await api(base, `/api/b/${board}`))[1].cards.map((c) => [c.id, c.column]);

test('Add column saves In progress as a template with its content, makes a column from it on a board with cards without losing any, and offers it on another board next to Empty column', async ({ open, page, base }) => {
  await open('#/b/checkout');
  const before = await placed(base, 'checkout');
  const doing = before.filter(([, col]) => col === 'doing').map(([id]) => id);
  expect(doing.length).toBeGreaterThan(0);

  await page.click('#add-col');
  const panel = page.locator('#tpl');
  await expect(panel.locator('.h')).toHaveText('New column from a template of your boards');
  await expect(panel.locator('.empty')).toBeVisible();
  await panel.getByRole('button', { name: 'Save a column of this board as a template' }).click();
  await panel.locator('#tpl-col').selectOption('doing');
  await expect(panel.locator('#tpl-name')).toHaveValue('In progress');
  await panel.locator('#tpl-name').fill('Launch week');
  await panel.getByText('Also content and attachments').click();
  await panel.getByRole('button', { name: 'Save template' }).click();
  await expect(page.locator('#toast')).toHaveText('Template Launch week saved. It shows on every board.');
  const item = panel.locator('.it', { hasText: 'Launch week' });
  await expect(item.locator('small')).toHaveText(`${doing.length} cards`);
  await expect(item.locator('.cl2 span')).toHaveCount(doing.length);
  await expect(item.locator('.cl2')).toHaveCSS('border-left-color', 'rgb(123, 97, 255)');

  await item.click();
  await expect(page.locator('#toast')).toHaveText(`Column Launch week added with ${doing.length} cards`);
  await expect(panel).toHaveCount(0);
  await expect(page.locator('.col[data-col="launch-week"] .c')).toHaveCount(doing.length);
  const after = await placed(base, 'checkout');
  for (const c of before) expect(after).toContainEqual(c);
  expect(after.length).toBe(before.length + doing.length);
  for (const [id] of before) await expect(page.locator(`.c[data-id="${id}"]`)).toHaveCount(1);

  await open('#/b/docs-site');
  await page.click('#add-col');
  await expect(page.locator('#tpl .it', { hasText: 'Launch week' })).toHaveAttribute('title', 'Saved on board checkout');
  await page.locator('#tpl').getByRole('button', { name: 'Empty column' }).click();
  await page.locator('#tpl-new').fill('Later');
  await page.keyboard.press('Enter');
  await expect(page.locator('.col[data-col="later"]')).toHaveCount(1);
  await expect(page.locator('#toast')).toHaveText('Column Later added');
  await page.click('#add-col');
  await expect(page.locator('#tpl')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.locator('#tpl')).toHaveCount(0);
});

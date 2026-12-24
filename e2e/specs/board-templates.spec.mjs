import { test, expect, api } from '../fixtures.mjs';

/**
 * Returns the sorted [title, column] pairs of the cards of `board` that are not archived, as the API gives them.
 * @param {string} base
 * @param {string} board
 * @returns {Promise<string[][]>}
 */
const cards = async (base, board) => (await api(base, `/api/b/${board}`))[1].cards.filter((c) => !c.archived).map((c) => [c.title, c.column]).sort();

test('the board name opens its menu: Switch board, New board, Save board as template and Archive board; Switch board goes home', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('#tb-name');
  await expect(page.locator('#tb-name')).toHaveAttribute('aria-expanded', 'true');
  const items = page.locator('#ctx-menu > .mi .mi-l');
  await expect(page.getByPlaceholder('Search board…')).toBeVisible();
  await expect(items).toHaveText(['Switch board', 'New board', /^Save board as template\s*columns, colors and, if you want, the cards$/, 'Archive board']);
  await expect(page.locator('#ctx-menu > .mi').first().locator('.mi-k')).toHaveText('Home');
  await page.locator('#ctx-menu .mi', { hasText: 'Switch board' }).click();
  await expect(page).toHaveURL(/#\/$/);
  await expect(page.locator('.tile.nb:not(.hid)')).toHaveText('New board');
});

test('Save board as template keeps the columns, card titles and the automatic photo as the background, and New board on the home creates a board from it with the same columns and cards', async ({ open, page, base }) => {
  await open('#/b/checkout');
  const before = await cards(base, 'checkout');
  expect(before.length).toBeGreaterThan(0);
  await page.click('#tb-name');
  await page.locator('#ctx-menu .mi', { hasText: 'Save board as template' }).click();
  const panel = page.locator('#btpl');
  await expect(panel.locator('.dbar .ttl')).toHaveText('Save board as template');
  await expect(panel.locator('input[value=titles]')).toBeChecked();
  await expect(panel.locator('.sc', { hasText: 'Cards with titles only' }).locator('small')).toHaveText(`${before.length} cards, each in its column, with the board's default text`);
  await expect(panel.locator('#btpl-bg')).toBeChecked();
  await panel.locator('#btpl-name').fill('Launch kit');
  await panel.getByRole('button', { name: 'Save template' }).click();
  await expect(page.locator('#toast')).toHaveText('Template Launch kit saved. It shows in New board.');
  await expect(panel).not.toHaveClass(/\bon\b/);

  await open('#/');
  await page.click('.tile.nb:not(.hid)');
  const nb = page.locator('#nbd');
  await expect(nb.locator('.it.on')).toContainText('Blank');
  await expect(nb.locator('.lock')).toContainText('Available on Cloud');
  const item = nb.locator('.it', { hasText: 'Launch kit' });
  await expect(item.locator('.tt2 small')).toHaveText(new RegExp(`· ${before.length} cards$`));
  await expect(item.locator('.kp')).toHaveText('cards with titles only · with background');
  await nb.locator('#nbd-name').fill('From launch kit');
  await item.click();
  await expect(item).toHaveClass(/\bon\b/);
  await nb.getByRole('button', { name: 'Create board' }).click();
  await expect(page).toHaveURL(/#\/b\/from-launch-kit$/);
  expect(await cards(base, 'from-launch-kit')).toEqual(before);
  const lanes = async (b) => (await api(base, `/api/b/${b}`))[1].board.lanes ?? null;
  expect(await lanes('from-launch-kit')).toEqual(await lanes('checkout'));
  const credits = (await api(base, '/backgrounds/credits.json'))[1];
  const sum = [...'checkout'].reduce((a, c) => a + c.charCodeAt(0), 0);
  const tpl = (await api(base, '/api/board-templates'))[1].find((t) => t.name === 'Launch kit');
  expect(tpl.meta.background).toEqual({ kind: 'builtin', id: credits[sum % credits.length].id });
  expect((await api(base, '/api/b/from-launch-kit'))[1].board.background).toEqual(tpl.meta.background);
  for (const [title] of before) await expect(page.locator('.c', { hasText: title }).first()).toBeVisible();
});

test('signed out, "AnyBoard Cloud" in Save board as template opens Settings on Cloud and starts the sign-in', async ({ open, page }) => {
  await page.addInitScript(() => { window.open = () => null; });
  await open('#/b/checkout');
  await page.click('#tb-name');
  await page.locator('#ctx-menu .mi', { hasText: 'Save board as template' }).click();
  const login = page.waitForRequest((r) => r.url().endsWith('/api/cloud/login'));
  await page.locator('#btpl .loc', { hasText: 'Share with the team' }).getByText('AnyBoard Cloud').click();
  await login;
  await expect(page.locator('#settings')).toHaveClass(/\bon\b/);
  await expect(page.locator('#btpl')).not.toHaveClass(/\bon\b/);
});

test('signed out, "Discover AnyBoard Cloud" in New board opens Settings on Cloud and starts the sign-in', async ({ open, page }) => {
  await page.addInitScript(() => { window.open = () => null; });
  await open('#/');
  await page.click('.tile.nb:not(.hid)');
  const login = page.waitForRequest((r) => r.url().endsWith('/api/cloud/login'));
  await page.locator('#nbd .lock').getByRole('link', { name: 'Discover AnyBoard Cloud' }).click();
  await login;
  await expect(page.locator('#settings')).toHaveClass(/\bon\b/);
  await expect(page.locator('#nbd')).not.toHaveClass(/\bon\b/);
});

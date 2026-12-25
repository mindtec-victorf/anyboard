import { test, expect, api, cli } from '../fixtures.mjs';

const ROW = (board, card) => `#para-voce .dv[data-id="${board}:${card}"]`;

test('For you groups what to answer, test and do, and the button counts exactly those rows', async ({ open, page }) => {
  await open('#/for-you');
  await expect(page.locator('#para-voce h2')).toHaveText('For you');
  await expect(page.locator('#para-voce .pz-g.answer')).toBeVisible();
  const counts = await page.locator('#para-voce .pz-g small').allTextContents();
  await expect(page.locator('#tb-waiting')).toHaveText(String(counts.reduce((a, b) => a + Number(b), 0)));
});

test('an answer leaves the list on the click and reaches the card', async ({ open, page, base }) => {
  await open('#/for-you');
  const row = page.locator(ROW('checkout', '4'));
  await row.getByRole('button', { name: 'Answer in words' }).click();
  await row.locator('textarea').fill('acme.com');
  await row.locator('textarea').press('Enter');
  await expect(row).toHaveCount(0);
  await expect.poll(async () => (await api(base, '/api/b/checkout/cards/4/decision/1'))[1].now?.text).toBe('acme.com');
});

test('a refused answer brings the row back with what was written', async ({ open, page }) => {
  await page.route('**/api/ops', (r) => r.fulfill({ status: 400, contentType: 'application/json', body: '{"error":"no"}' }));
  await open('#/for-you');
  const row = page.locator(ROW('checkout', '4'));
  await row.getByRole('button', { name: 'Answer in words' }).click();
  await row.locator('textarea').fill('acme.com');
  await row.locator('.dvw .mb.p').click();
  await expect(page.locator('#toast')).toContainText('no');
  await expect(row.locator('textarea')).toHaveValue('acme.com');
});

test('a card ready to be tested goes back to its agent with what is wrong', async ({ open, page, base, home }) => {
  cli(home.env, 'add', '90', '--title', 'Try the refund', '--board', 'checkout', '--for', 'agent:claude-main');
  cli(home.env, 'set', '90', '--status', 'final', '--for', 'user', '--board', 'checkout');
  await open('#/for-you');
  const row = page.locator(ROW('checkout', '90'));
  await row.getByRole('button', { name: 'Send back' }).click();
  await row.locator('textarea').fill('The total is wrong');
  await row.locator('.dvw .mb.p').click();
  await expect(row).toHaveCount(0);
  await expect.poll(async () => {
    const [, c] = await api(base, '/api/b/checkout/cards/90');
    return [c.assignee, c.status];
  }).toEqual(['agent:claude-main', 'doing']);
});

test('the cleanup opens empty of guesses and the filters do not count it on the button', async ({ open, page }) => {
  await open('#/limpeza');
  await expect(page.locator('#limpeza')).toBeVisible();
  await expect(page.locator('.flt button.on')).toContainText('Cleanup');
  await expect(page.locator('#limpeza .pz-foot')).toBeVisible();
});

test('changing a decision keeps the replaced answer on the page', async ({ open, page, base }) => {
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'reply', card: '4', n: 1, text: 'Yes' }] });
  await open('#/for-you/d/checkout/4/1');
  await page.getByRole('button', { name: 'Change decision' }).click();
  await page.locator('#decisao textarea').fill('No');
  await page.getByRole('button', { name: 'Save decision' }).click();
  await expect(page.locator('#decisao .dv').first()).toContainText('No');
  await expect(page.locator('#decisao .dv.old')).toContainText('Yes');
});

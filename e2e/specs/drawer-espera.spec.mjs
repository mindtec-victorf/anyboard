import { test, expect, api, startServer } from '../fixtures.mjs';

const CARD = '#/b/checkout/c/6';
const texts = async (base) => (await api(base, '/api/b/checkout/cards/6'))[1].messages.map((m) => m.text);
const say = async (page, text) => {
  await page.fill('#compose', text);
  await page.press('#compose', 'Enter');
};
const late = (page) => page.locator('#drawer .unsend');
const go = async (page, base, path = CARD) => {
  await page.goto(`${base}/${path}`);
  await page.locator('#compose').waitFor({ state: 'attached' });
};
const down = (page) => page.route('**/api/ops', (r) => r.abort());

test('comments written without a connection wait on the card, survive closing it and a reload, and go out once and in order', async ({ page, base }) => {
  await go(page, base);
  await down(page);
  await say(page, 'primeiro');
  await expect(late(page)).toHaveCount(1);
  await expect(page.locator('#drawer .bub', { hasText: 'primeiro' })).toContainText('waiting for the connection');
  await say(page, 'segundo');
  await expect(late(page)).toHaveCount(2);
  await page.keyboard.press('Escape');
  await page.reload();
  await go(page, base);
  await expect(late(page)).toHaveCount(2);
  expect(await texts(base)).not.toContain('primeiro');
  await page.unroute('**/api/ops');
  await expect(late(page)).toHaveCount(0, { timeout: 15_000 });
  expect((await texts(base)).slice(-2)).toEqual(['primeiro', 'segundo']);
  await page.waitForTimeout(6000);
  expect((await texts(base)).filter((t) => t === 'primeiro' || t === 'segundo')).toHaveLength(2);
});

test('a comment the server wrote but whose answer was lost is not written again, nor shown twice', async ({ page, base }) => {
  await go(page, base);
  let lost = 0;
  await page.route('**/api/ops', async (r) => {
    await r.fetch();
    if (lost++) return r.continue();
    await r.abort();
  });
  await say(page, 'uma vez só');
  await expect.poll(() => lost, { timeout: 15_000 }).toBeGreaterThan(1);
  await expect(late(page)).toHaveCount(0);
  await expect(page.locator('#drawer .bub', { hasText: 'uma vez só' })).toHaveCount(1);
  expect((await texts(base)).filter((t) => t === 'uma vez só')).toHaveLength(1);
});

test('a comment and an answer in a thread written while the server is stopped go out when it starts again', async ({ page, home }) => {
  const first = await startServer(home.env);
  await api(first.url, '/api/ops', { board: 'checkout', by: 'user:Ana', ops: [{ op: 'message', card: '6', text: 'oi' }] });
  await go(page, first.url);
  first.proc.kill();
  await new Promise((ok) => first.proc.once('exit', ok));
  await page.locator('#drawer .rxr').last().click();
  await page.fill('#reply-box', 'resposta');
  await page.press('#reply-box', 'Enter');
  await say(page, 'depois dela');
  await expect(late(page)).toHaveCount(2);
  const again = await startServer(home.env, new URL(first.url).port);
  try {
    await expect(late(page)).toHaveCount(0, { timeout: 20_000 });
    const list = (await api(again.url, '/api/b/checkout/cards/6'))[1].messages;
    expect(list.map((m) => m.text).slice(-2)).toEqual(['oi', 'depois dela']);
    expect(list.at(-2).replies.map((r) => r.text)).toEqual(['resposta']);
  } finally {
    again.proc.kill();
  }
});

test('a refused comment goes back to its box with the reason, and one the person gives up is not sent', async ({ page, base }) => {
  await go(page, base);
  await page.route('**/api/ops', (r) => r.fulfill({ status: 403, contentType: 'application/json', body: '{"error":"your role cannot do this on this board"}' }));
  await say(page, 'recusado');
  await expect(page.locator('#compose')).toHaveValue('recusado');
  await expect(page.locator('#toast')).toContainText('does not allow it');
  await expect(late(page)).toHaveCount(0);
  await page.unroute('**/api/ops');
  await down(page);
  await say(page, 'desisti');
  await late(page).click();
  await expect(page.locator('#compose')).toHaveValue('desisti');
  await expect(late(page)).toHaveCount(0);
  await page.unroute('**/api/ops');
  await page.waitForTimeout(6000);
  expect(await texts(base)).not.toContain('desisti');
});

test('an answer to a question does not wait for the connection: it goes back to its box', async ({ page, base }) => {
  await page.goto(`${base}/#/b/checkout/c/4`);
  await page.locator('#answer').waitFor();
  await down(page);
  await page.fill('#answer', 'app.acme.com');
  await page.click('#send-answer');
  await expect(page.locator('#toast')).toContainText('did not answer');
  await expect(page.locator('#answer')).toHaveValue('app.acme.com');
  await expect(late(page)).toHaveCount(0);
  await page.unroute('**/api/ops');
  await page.waitForTimeout(6000);
  expect((await api(base, '/api/b/checkout/cards/4'))[1].messages.at(-1).replies).toEqual([]);
});

test('a comment that waits is neither shown to nor sent as another person', async ({ page, base }) => {
  let me = 'ana';
  await page.route('**/api/config', async (r) => {
    const res = await r.fetch();
    await r.fulfill({ response: res, json: { ...(await res.json()), me } });
  });
  await go(page, base);
  await down(page);
  await say(page, 'da ana');
  await expect(late(page)).toHaveCount(1);
  me = 'bia';
  await page.reload();
  await go(page, base);
  await page.unroute('**/api/ops');
  await page.waitForTimeout(6000);
  await expect(page.locator('#drawer')).not.toContainText('da ana');
  expect(await texts(base)).not.toContain('da ana');
  me = 'ana';
  await page.reload();
  await expect.poll(() => texts(base), { timeout: 15_000 }).toContain('da ana');
});

for (const [width, height] of [[320, 640], [360, 640]]) {
  test(`on a phone of ${width}x${height} the fields and the message box open closed, and stay as the person left them`, async ({ page, base }) => {
    await page.setViewportSize({ width, height });
    await go(page, base);
    const [fields, talk] = [page.locator('#fold-fields'), page.locator('#fold-talk')];
    await expect(fields).toHaveAttribute('aria-expanded', 'false');
    await expect(talk).toHaveAttribute('aria-expanded', 'false');
    await expect(page.locator('#drawer .chips')).toBeHidden();
    await expect(page.locator('#compose')).toBeHidden();
    expect((await page.locator('#drawer .db').boundingBox()).height).toBeGreaterThan(height / 2);
    await fields.focus();
    await page.keyboard.press('Enter');
    await expect(fields).toHaveAttribute('aria-expanded', 'true');
    await expect(fields).toBeFocused();
    await expect(page.locator('#drawer .chips')).toBeVisible();
    await talk.focus();
    await page.keyboard.press('Space');
    await expect(page.locator('#compose')).toBeFocused();
    await page.keyboard.type('rascunho');
    await page.setViewportSize({ width, height: 380 });
    await api(base, '/api/ops', { board: 'checkout', by: 'user:Ana', ops: [{ op: 'message', card: '6', text: 'chegou' }] });
    await expect(page.locator('#drawer')).toContainText('chegou');
    await expect(page.locator('#compose')).toHaveValue('rascunho');
    await expect(page.locator('#compose')).toBeFocused();
    await expect(page.locator('#drawer .chips')).toBeVisible();
    await page.setViewportSize({ width, height });
    await page.reload();
    await expect(page.locator('#compose')).toBeVisible();
    await expect(page.locator('#compose')).toHaveValue('rascunho');
  });
}

for (const [width, height] of [[390, 844], [1440, 1000], [500, 900]]) {
  test(`at ${width}x${height} the fields and the message box are open and have no button to close them`, async ({ page, base }) => {
    await page.setViewportSize({ width, height });
    await go(page, base);
    await expect(page.locator('#drawer .chips')).toBeVisible();
    await expect(page.locator('#compose')).toBeVisible();
    await expect(page.locator('.lowf')).toHaveCount(0);
  });
}

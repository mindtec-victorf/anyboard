import { test, expect, api, cli } from '../fixtures.mjs';

/**
 * Returns card `id` of the checkout board as the API gives it.
 * @param {string} base
 * @param {string} id
 * @returns {Promise<any>}
 */
const card = async (base, id) => (await api(base, `/api/b/checkout/cards/${id}`))[1];

test('card 3 opens on Conversation with the description post; Files shows the attachment; Esc goes back to the board', async ({ open, page }) => {
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on');
  expect((await page.locator('#drawer .tabs button').allInnerTexts())[0].trim()).toMatch(/^Conversation/);
  await expect(page.locator('#drawer .db .op')).toHaveCount(1);
  expect(await page.locator('#drawer .ev').count()).toBeGreaterThanOrEqual(1);
  await page.click('#drawer .tabs button[data-tab="files"]');
  await page.waitForSelector('#drawer .fr');
  expect(await page.innerText('#drawer .fs')).toContain('fraud-checks-prd.md');
  await page.keyboard.press('Escape');
  await page.waitForFunction("() => location.hash === '#/b/checkout'");
  await page.waitForSelector('#drawer:not(.on)', { state: 'attached' });
});

test('the open request of card 4 is a highlighted bubble with the answer box in its thread, and Reply focuses that box', async ({ open, page }) => {
  await open('#/b/checkout/c/4');
  await page.waitForSelector('#drawer.on .mw:has(.msg.ask) > .thr #answer');
  expect(await page.innerText('#drawer .msg.ask')).toContain('Which domain should the passkey use?');
  await page.locator('#drawer .msg.ask .rq').click();
  await page.waitForFunction("() => document.activeElement?.id === 'answer'");
});

test('a right click on a message opens Reply, Set as description, Copy text, Quote and Delete; Reply opens a box under the message', async ({ open, page, base }) => {
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'message', card: '5', by: 'claude', text: 'menu?' }] });
  await open('#/b/checkout/c/5');
  const msg = page.locator('#drawer .msg').last();
  await msg.waitFor();
  await msg.locator('.md').click({ button: 'right' });
  await expect(page.locator('#ctx-menu button')).toHaveText(['Reply', 'Set as description', 'Copy text', 'Quote', 'Delete']);
  await page.locator('#ctx-menu button', { hasText: 'Reply' }).click();
  await expect(page.locator('#ctx-menu')).toHaveCount(0);
  await page.locator('#drawer .mw').last().locator('.thr #reply-box').waitFor();
});

test('a screenshot pasted into the answer becomes an attachment, and the answer names it and hands the card back', async ({ open, page, base }) => {
  await open('#/b/checkout/c/4');
  await page.waitForSelector('#answer');
  await page.click('#answer');
  await page.keyboard.type('Use login.acme.dev');
  await page.evaluate(() => {
    const png = Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=='), (c) => c.charCodeAt(0));
    const dt = new DataTransfer();
    dt.items.add(new File([png], 'shot.png', { type: 'image/png' }));
    document.getElementById('answer').dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
  });
  await page.waitForFunction("() => document.querySelector('.files-in').textContent.includes('shot.png')");
  await page.click('#send-answer');
  await page.waitForFunction("() => !document.getElementById('answer')");
  await expect.poll(async () => (await card(base, '4')).messages[0].reply?.text ?? '').toContain('shot.png');
  const c = await card(base, '4');
  expect(c.files.map((f) => f.name)).toEqual(['shot.png']);
  const reply = c.messages[0].reply.text;
  expect(reply).toContain('Use login.acme.dev');
  expect(reply).toContain('shot.png');
  expect(c.assignee).not.toBe('user');
});

test('the conversation shows the newest 40 items and "Show N earlier" reveals the rest', async ({ open, page, base }) => {
  await api(base, '/api/ops', { board: 'checkout', ops: Array.from({ length: 45 }, (_, i) => ({ op: 'note', card: '5', text: `step ${i}` })) });
  await open('#/b/checkout/c/5');
  await page.waitForSelector('#drawer.on .ev');
  await expect(page.locator('#drawer .ev, #drawer .msg')).toHaveCount(40);
  await page.click('#drawer .more');
  expect(await page.locator('#drawer .ev, #drawer .msg').count()).toBeGreaterThanOrEqual(45);
});

test("editing a chip after an agent changed the card is refused: the page says so and shows the agent's version", async ({ open, page, base }) => {
  await open('#/b/checkout/c/5');
  await page.locator('#drawer .chips button', { hasText: 'Due' }).click();
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'set', card: '5', changes: { estimate: '50h' } }] });
  await page.fill('#drawer input[name="due"]', '01/31/2027');
  await page.waitForFunction("() => document.getElementById('toast').textContent.includes('changed')");
  const c = await card(base, '5');
  expect(c.estimate).toBe('50h');
  expect(c.due).not.toBe('2027-01-31');
});

test('the due chip takes a date and an optional time: the date saves alone, the time joins it, and the card on the board shows the time', async ({ open, page, base }) => {
  await open('#/b/checkout/c/5');
  await page.locator('#drawer .chips button', { hasText: 'Due' }).click();
  await expect(page.locator('#drawer input[name="due_time"]')).toHaveAttribute('type', 'time');
  await page.fill('#drawer input[name="due"]', '01/31/2027');
  await expect.poll(async () => (await card(base, '5')).due).toBe('2027-01-31');
  await page.locator('#drawer .chips button', { hasText: 'Due: 2027-01-31' }).click();
  await page.fill('#drawer input[name="due_time"]', '18:30');
  await expect.poll(async () => (await card(base, '5')).due).toBe('2027-01-31T18:30');
  await expect(page.locator('#drawer .chips button', { hasText: 'Due: 2027-01-31 18:30' })).toBeVisible();
  await expect(page.locator('.c[data-id="5"] .rdue')).toContainText('18:30');
  await page.locator('#drawer .chips button', { hasText: 'Due: 2027-01-31 18:30' }).click();
  await expect(page.locator('#drawer input[name="due_time"]')).toHaveValue('18:30');
  await page.fill('#drawer input[name="due_time"]', '');
  await expect.poll(async () => (await card(base, '5')).due).toBe('2027-01-31');
});

test('the priority chip is a dropdown that saves on choice', async ({ open, page, base }) => {
  await open('#/b/checkout/c/5');
  const want = Math.min((await card(base, '5')).priority ?? 0, 3) % 3 + 1;
  await page.locator('#drawer .chips button.pv-dd', { hasText: 'Priority' }).click();
  await page.locator('#ctx-menu button.mi').nth(want - 1).click();
  await expect(page.locator('#drawer .chips .pr')).toBeVisible();
  await expect.poll(async () => (await card(base, '5')).priority).toBe(want);
});

test('each priority has its colour', async ({ open, page, base }) => {
  await api(base, '/api/ops', { board: 'checkout', ops: [3, 4, 5].map((id, i) => ({ op: 'set', card: String(id), changes: { priority: i + 1 } })) });
  await open('#/b/checkout');
  const want = await page.evaluate(() => Object.fromEntries(['high', 'medium', 'low'].map((k) => {
    const probe = document.body.appendChild(document.createElement('i'));
    probe.style.color = `var(--prio-${k})`;
    const rgb = getComputedStyle(probe).color;
    probe.remove();
    return [k, { raw: getComputedStyle(document.documentElement).getPropertyValue(`--prio-${k}`).trim(), rgb }];
  })));
  expect(Object.values(want).map((w) => w.raw)).toEqual(['#d9534f', '#e0a526', '#3aa55d']);
  const dot = (sel) => page.locator(sel).first().evaluate((e) => getComputedStyle(e).backgroundColor);
  for (const [i, k] of ['high', 'medium', 'low'].entries()) {
    expect(await dot(`.c[data-id="${i + 3}"] .dots i:first-child`), `card ${k}`).toBe(want[k].rgb);
  }
  await page.click('#tb-table');
  await page.waitForSelector('#table tr.r');
  for (const k of ['high', 'medium', 'low']) {
    expect(await dot(`#table .pr.${k} i`), `table ${k}`).toBe(want[k].rgb);
  }
  for (const [i, k] of ['high', 'medium', 'low'].entries()) {
    await open(`#/b/checkout/c/${i + 3}`);
    expect(await dot(`#drawer .chips .pr.${k} i`), `drawer ${k}`).toBe(want[k].rgb);
  }
});

test('More lists the approved fields', async ({ open, page }) => {
  await open('#/b/checkout/c/5');
  await page.locator('#drawer .chips button', { hasText: 'More' }).click();
  expect(await page.locator('#ctx-menu button.mi .mi-l').evaluateAll((l) => l.map((x) => x.firstChild.textContent))).toEqual(['Next', 'Situation', 'Estimate', 'Spent', 'Blocked by', 'Waiting on']);
  await page.locator('#ctx-menu button.mi', { hasText: 'Situation' }).click();
  await expect(page.locator('#drawer input[name="situation"]')).toBeFocused();
});

test('messages render bold, links and lists as elements and never as HTML; Quote puts the message on top of the box', async ({ open, page, base }) => {
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'message', card: '5', by: 'claude', text: '**ok** see [docs](https://e.com)\n\n- one\n- two\n\n<img src=x onerror=alert(1)>' }] });
  await open('#/b/checkout/c/5');
  const bub = page.locator('#drawer .msg').last();
  await bub.waitFor();
  expect(await bub.locator('.md b').innerText()).toBe('ok');
  await expect(bub.locator('.md a[href="https://e.com"]')).toHaveCount(1);
  await expect(bub.locator('.md ul li')).toHaveCount(2);
  await expect(bub.locator('img')).toHaveCount(0);
  await bub.locator('.q', { hasText: 'Quote' }).click();
  await page.waitForSelector('#drawer .compose .quote');
  await page.fill('#compose', 'agreed');
  await page.click('#drawer .compose .btn');
  await page.waitForFunction("() => !document.querySelector('#drawer .compose .quote')");
  await expect.poll(async () => (await card(base, '5')).messages.at(-1)?.text ?? '').toMatch(/^> \*\*[\s\S]*\*\*ok\*\* see[\s\S]*agreed$/);
});

test('Not now hides the request for this browser session without writing anything', async ({ open, page, base }) => {
  await open('#/b/checkout/c/4');
  await page.locator('#drawer .qa button', { hasText: 'Not now' }).click();
  await expect(page.locator('#answer')).toHaveCount(0);
  expect((await card(base, '4')).requests_open).toBe(1);
});

test('the robot button asks the server for a terminal with the agent on the open card and says where it opened', async ({ open, page }) => {
  await open('#/b/checkout/c/3');
  const seen = [];
  await page.route('**/agent', (route) => {
    seen.push(route.request().url());
    route.fulfill({ status: 202, contentType: 'application/json', body: '{"dir": "/w/acme", "prompt": "x"}' });
  });
  await page.waitForSelector('#drawer.on #to-agent');
  await page.click('#to-agent');
  await page.waitForFunction("() => document.getElementById('toast').textContent.includes('/w/acme')");
  expect(seen[0]).toMatch(/\/api\/b\/checkout\/cards\/3\/agent$/);
});

test('a message with more than two answers folds its thread as "3 replies" and opens on click; Reply adds an answer', async ({ open, page, base }) => {
  const ops = [{ op: 'message', card: '5', text: 'plan?' }, ...[0, 1, 2].map((i) => ({ op: 'reply', card: '5', n: 1, text: `r${i}` }))];
  await api(base, '/api/ops', { board: 'checkout', ops });
  await open('#/b/checkout/c/5');
  const mw = page.locator('#drawer .mw:has(.msg[data-n="1"])');
  await mw.locator('.tlink').waitFor();
  expect(await mw.locator('.tlink').innerText()).toContain('3 replies');
  await mw.locator('.tlink').click();
  await expect(mw.locator('.thr .rep')).toHaveCount(3);
  await mw.locator('.msg .rq').click();
  await page.fill('#reply-box', 'r3');
  await page.click('#send-reply');
  await page.waitForFunction(`() => document.querySelectorAll('#drawer .mw:has(.msg[data-n="1"]) .thr .rep').length === 4`);
  await expect.poll(async () => (await card(base, '5')).messages[0].replies.map((r) => r.text)).toEqual(['r0', 'r1', 'r2', 'r3']);
});

test('a question an agent session asked carries the Back to the session button on its message and its history line; the button lists the Claude app', async ({ open, page, home }) => {
  cli({ ...home.env, DEVBOARD_SESSION: 'e2e-session', CLAUDE_CODE_HOST_SESSION_ID: 'local_e2e' }, 'ask', '5', 'Ship on Friday?', '--board', 'checkout', '--by', 'claude-main');
  await open('#/b/checkout/c/5');
  await page.waitForSelector('#drawer.on .msg.ask .bk');
  await expect(page.locator('#drawer .ev .bk')).not.toHaveCount(0);
  await page.locator('#drawer .msg.ask .bk').click();
  await page.waitForSelector('.menu.sess');
  expect(await page.innerText('.menu.sess')).toContain('Session in the Claude app');
  expect(await page.innerText('.menu.sess')).toContain('Open in the Claude app');
  await page.keyboard.press('Escape');
  await page.waitForSelector('.menu.sess', { state: 'detached' });
});

test('the formatting bar writes markdown, @ offers agents and boards as chips, and a reaction toggles from the emoji row next to Reply', async ({ open, page, base }) => {
  await api(base, '/api/ops', { board: 'checkout', ops: [{ op: 'message', card: '5', by: 'claude-main', text: 'pronto?' }, { op: 'reply', card: '5', n: 1, by: 'claude-main', text: 'sim' }] });
  await open('#/b/checkout/c/5');
  await page.waitForSelector('#drawer .compose .tb');
  await page.fill('#compose', 'texto ');
  await page.click('#compose');
  await page.keyboard.press('End');
  await page.keyboard.press('Shift+ArrowLeft');
  await page.click('#drawer .tb button[aria-label="Bold"]');
  await expect(page.locator('#compose')).toHaveValue('texto** **');
  await page.fill('#compose', 'olha ');
  await page.click('#drawer .tb button[aria-label="Mention a person or agent"]');
  await page.keyboard.type('claude-m');
  await expect(page.locator('#mention-list button')).toHaveText([/claude-main\s*agent/]);
  await expect(page.locator('#drawer .tb button[data-k="at"]')).toHaveAttribute('aria-pressed', 'true');
  await page.keyboard.press('Enter');
  await expect(page.locator('#mention-list')).toHaveCount(0);
  await expect(page.locator('#drawer .tb button[data-k="at"]')).toHaveAttribute('aria-pressed', 'false');
  await page.click('#drawer .tb button[aria-label="Mention a board"]');
  await page.keyboard.type('docs');
  await page.locator('#mention-list button', { hasText: 'Docs site refresh' }).click();
  await expect(page.locator('#compose')).toHaveValue('olha @[claude-main](agent:claude-main) @[Docs site refresh](board:docs-site) ');
  await page.click('#drawer .compose .btn');
  const mine = page.locator('#drawer .msg').last();
  await mine.locator('.mn.a').waitFor();
  await expect(mine.locator('.mn.a')).toHaveText('claude-main');
  await expect(mine.locator('a.mn.q[href="#/b/docs-site"]')).toHaveText('Docs site refresh');
  const first = page.locator('#drawer .mw').first();
  await first.locator(".msg .rxa").click();
  await page.locator('#ctx-menu.emo button', { hasText: '🎉' }).click();
  await expect(first.locator('.msg .rxe.me')).toHaveText('🎉 1');
  await first.locator(".thr .rep .rxa").click();
  await page.locator('#ctx-menu.emo button', { hasText: '👍' }).click();
  await expect(first.locator('.thr .rxe.me')).toHaveText('👍 1');
  await first.locator('.msg .rxe.me').click();
  await expect(first.locator('.msg .rxe')).toHaveCount(0);
  await first.locator('.thr .rep .rxr', { hasText: 'Reply' }).click();
  await first.locator('.thr #reply-box').waitFor();
  const m = (await card(base, '5')).messages[0];
  expect(m.reactions).toBeUndefined();
  expect(m.replies[0].reactions).toEqual([{ emoji: '👍', by: ['human'] }]);
});

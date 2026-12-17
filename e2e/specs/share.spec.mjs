import { test, expect } from '../fixtures.mjs';

const PEOPLE = {
  board: 'checkout',
  role: 'admin',
  owner: 1,
  access: 'space',
  people: [
    { id: 1, email: 'ana@x.test', handle: 'ana', name: 'Ana Souza', photo: null, guest: false, role: 'admin', rule: null, agents: 2 },
    { id: 2, email: 'bruno@x.test', handle: 'bruno', name: 'Bruno Lima', photo: null, guest: true, role: 'editor', rule: null, agents: 0 },
  ],
  teams: [{ id: 7, name: 'Design', size: 3, role: 'viewer' }],
  invites: [{ email: 'carla@fora.test', role: 'viewer', by: 1, expires: 0 }],
};

/**
 * Puts the page behind a fake AnyBoard Cloud: `/api/config` says `behind`, and the Cloud's own routes answer as the Cloud does for Ana Souza (id 1), admin of board checkout in the space Casa, with Bruno Lima as a guest, the team Design and a pending invite. Every POST to `/cloud/api/…` lands in the returned list as {path, body}; `answer` gives the body of a POST answer (null for an empty 204).
 * @param {import('@playwright/test').Page} page
 * @param {(path: string, body: any) => any} [answer]
 * @returns {Promise<{path: string, body: any}[]>}
 */
async function behind(page, answer = () => null) {
  const posts = [];
  await page.route('**/api/config', async (r) => {
    const res = await r.fetch();
    r.fulfill({ response: res, json: { ...(await res.json()), behind: true } });
  });
  await page.route('**/cloud/api/**', (r) => {
    const path = new URL(r.request().url()).pathname.replace('/cloud/api/', '');
    if (r.request().method() === 'POST') {
      const body = r.request().postDataJSON();
      posts.push({ path, body });
      const out = answer(path, body);
      return out === null ? r.fulfill({ status: 204 }) : r.fulfill({ json: out });
    }
    if (path === 'me') return r.fulfill({ json: { user: { id: 1, email: 'ana@x.test', handle: 'ana', name: 'Ana Souza' }, space: 1, spaces: [], origin: 'https://c.example.test' } });
    if (path === 'space') return r.fulfill({ json: { space: { id: 1, name: 'Casa' }, members: [{ id: 1, email: 'ana@x.test', handle: 'ana', name: 'Ana Souza' }, { id: 2, email: 'bruno@x.test', handle: 'bruno', name: 'Bruno Lima' }, { id: 4, email: 'eli@x.test', handle: 'dora@x.test', name: 'Dora Reis' }, { id: 3, email: 'dora@x.test', handle: 'dora', name: 'Dora Reis' }, { id: 5, email: 'rui@x.test', handle: 'rui', name: 'Rui Alves' }], teams: [{ id: 7, name: 'Design' }], apps: [], keys: [] } });
    if (path === 'boards/checkout/people') return r.fulfill({ json: PEOPLE });
    return r.fulfill({ status: 404, json: {} });
  });
  return posts;
}

/**
 * Opens board checkout behind the fake Cloud and its Share popover, and waits for the rows.
 * @param {import('@playwright/test').Page} page
 * @param {(path: string) => Promise<any>} open
 */
async function openShare(page, open) {
  await open('#/b/checkout');
  await page.click('#top #share-btn');
  await expect(page.locator('#share .person')).toHaveCount(4);
}

test('on this computer the board bar has no Share button, no avatars and calls no Cloud route', async ({ open, page }) => {
  const cloud = [];
  page.on('request', (r) => { if (r.url().includes('/cloud/api/')) cloud.push(r.url()); });
  await open('#/b/checkout');
  await expect(page.locator('#top .foryou-pill')).toBeVisible();
  await expect(page.locator('#share-btn')).toHaveCount(0);
  await expect(page.locator('#share-ppl')).toHaveCount(0);
  expect(cloud).toEqual([]);
});

test('behind the Cloud a board shows who opens it and Share before For you; the home does not', async ({ open, page }) => {
  await behind(page);
  await open('#/');
  await expect(page.locator('#top .foryou-pill')).toBeVisible();
  await expect(page.locator('#share-btn')).toHaveCount(0);
  await open('#/b/checkout');
  await expect(page.locator('#top #share-btn')).toHaveText('Share');
  await expect(page.locator('#top #share-ppl .av')).toHaveCount(2);
  await expect(page.locator('#top #share-ppl .av').first()).toHaveAttribute('title', 'Ana Souza · Owner');
  const order = await page.locator('#top').evaluate((t) => [...t.children].map((c) => c.id || c.className));
  expect(order.indexOf('share-ppl')).toBe(order.indexOf('share-btn') - 1);
  expect(order[order.indexOf('share-btn') + 1]).toContain('foryou-pill');
});

test('the Share popover lists people, the team and the pending invite with their roles, the access and the rule of the agents', async ({ open, page }) => {
  await behind(page);
  await openShare(page, open);
  const rows = page.locator('#share .person');
  await expect(rows.nth(0)).toContainText('Ana Souza');
  await expect(rows.nth(0)).toContainText('(you)');
  await expect(rows.nth(0)).toContainText('ana@x.test · 2 agents');
  await expect(rows.nth(0).locator('.role')).toHaveText('Owner');
  await expect(rows.nth(1).locator('.tag')).toHaveText('Guest');
  await expect(rows.nth(1).locator('.role')).toHaveText('Can edit');
  await expect(rows.nth(2)).toContainText('3 people · the agents follow each person');
  await expect(rows.nth(3).locator('.tag')).toHaveText('Pending');
  await expect(page.locator('#share .gen b')).toHaveText('Whole space');
  await expect(page.locator('#share .ft')).toContainText("Each person's agents follow that person's access and never go past it.");
  await expect(page.locator('#share [role=tab]')).toHaveCount(0);
});

test('Invite asks the Cloud for the e-mail as Can view and offers the invite link when the person is outside the space', async ({ open, page }) => {
  const posts = await behind(page, () => ({ pending: true, url: 'https://c.example.test/cloud/#/convite/abc', mailed: true }));
  await openShare(page, open);
  await page.fill('#share .add input', 'eva@fora.test');
  await page.click('#share .add button');
  await expect.poll(() => posts).toEqual([{ path: 'boards/checkout/people', body: { email: 'eva@fora.test', role: 'viewer' } }]);
  await expect(page.locator('#share .msg')).toContainText('Invite created for eva@fora.test.');
  await expect(page.locator('#share .msg button')).toHaveText('Copy the invite');
});

test('Invite matches a typed e-mail only by e-mail, a name or handle only when one member has it, and says the e-mail it resolved', async ({ open, page }) => {
  const posts = await behind(page, (path) => (path.endsWith('/people') ? { id: 3, pending: false } : null));
  await openShare(page, open);
  await page.fill('#share .add input', 'DORA@x.test');
  await page.click('#share .add button');
  await expect(page.locator('#share .msg')).toHaveText('dora@x.test now opens the board.');
  await page.fill('#share .add input', 'Dora Reis');
  await page.click('#share .add button');
  await expect(page.locator('#share .msg')).toHaveText('More than one person in the space has that name; write their e-mail.');
  await page.fill('#share .add input', 'rui');
  await page.click('#share .add button');
  await expect(page.locator('#share .msg')).toHaveText('rui@x.test now opens the board.');
  await page.fill('#share .add input', 'design');
  await page.click('#share .add button');
  await expect(page.locator('#share .msg')).toHaveText('Design now opens the board.');
  await expect.poll(() => posts).toEqual([
    { path: 'boards/checkout/people', body: { email: 'dora@x.test', role: 'viewer' } },
    { path: 'boards/checkout/people', body: { email: 'rui@x.test', role: 'viewer' } },
    { path: 'boards/checkout/access', body: { kind: 'team', subject: 7, role: 'viewer' } },
  ]);
  await page.fill('#share .add input', 'nobody');
  await page.click('#share .add button');
  await expect(page.locator('#share .msg')).toHaveText('Write an e-mail, or the name of someone in the space or of a team.');
});

test("a person's menu changes the role, sets one rule for their agents and removes them", async ({ open, page }) => {
  const posts = await behind(page);
  await openShare(page, open);
  await expect(page.locator('#share .person').nth(0).locator('button')).toHaveCount(0);
  await page.locator('#share .person').nth(1).locator('.role button').click();
  const menu = page.locator('#ctx-menu');
  await expect(menu.locator('.mh')).toHaveText("Bruno's agents · one rule for all");
  await expect(menu.locator('[aria-checked=true]')).toHaveCount(2);
  await expect(menu.locator('button[disabled]')).toHaveCount(0);
  await menu.getByRole('menuitemradio', { name: /^Can comment/ }).first().click();
  await expect.poll(() => posts.at(-1)).toEqual({ path: 'boards/checkout/people', body: { email: 'bruno@x.test', role: 'commenter' } });
  await expect(page.locator('#share .msg')).toHaveText('Role changed to Can comment.');
  await page.locator('#share .person').nth(1).locator('.role button').click();
  await menu.getByRole('menuitemradio', { name: /^Can view/ }).last().click();
  await expect.poll(() => posts.at(-1)).toEqual({ path: 'boards/checkout/agents', body: { person: 2, rule: 'viewer' } });
  await expect(page.locator('#share .msg')).toHaveText("This person's agents now: Can view.");
  await page.locator('#share .person').nth(1).locator('.role button').click();
  await menu.getByRole('menuitem', { name: /^Remove from board/ }).click();
  await expect.poll(() => posts.at(-1)).toEqual({ path: 'boards/checkout/people', body: { email: 'bruno@x.test', role: null } });
  await expect(page.locator('#share .msg')).toHaveText('Access removed.');
});

test("a team's role and a pending invite's role go to their own routes", async ({ open, page }) => {
  const posts = await behind(page);
  await openShare(page, open);
  await page.locator('#share .person').nth(2).locator('.role button').click();
  await expect(page.locator('#ctx-menu .mh')).toHaveCount(0);
  await page.locator('#ctx-menu').getByRole('menuitemradio', { name: /^Can edit/ }).click();
  await expect.poll(() => posts.at(-1)).toEqual({ path: 'boards/checkout/access', body: { kind: 'team', subject: 7, role: 'editor' } });
  await page.locator('#share .person').nth(3).locator('.role button').click();
  await page.locator('#ctx-menu').getByRole('menuitemradio', { name: /^Admin/ }).click();
  await expect.poll(() => posts.at(-1)).toEqual({ path: 'boards/checkout/people', body: { email: 'carla@fora.test', role: 'admin' } });
});

test('Change opens the access dropdown; Only people invited sets it and a 403 says only the owner changes it', async ({ open, page }) => {
  const posts = await behind(page);
  await openShare(page, open);
  await page.click('#share .gen button');
  const menu = page.locator('#ctx-menu');
  await expect(menu.getByRole('menuitemradio', { name: /^Whole space/ })).toHaveAttribute('aria-checked', 'true');
  await expect(menu).toContainText('Every member of Casa opens it.');
  await menu.getByRole('menuitemradio', { name: /^Only people invited/ }).click();
  await expect.poll(() => posts.at(-1)).toEqual({ path: 'boards/checkout', body: { access: 'invited' } });
  await expect(page.locator('#share .msg')).toHaveText('Now only people invited open the board.');
  await page.unroute('**/cloud/api/**');
  await page.route('**/cloud/api/**', (r) => (r.request().method() === 'POST' ? r.fulfill({ status: 403, json: { error: 'forbidden' } }) : r.fulfill({ json: PEOPLE })));
  await page.click('#share .gen button');
  await menu.getByRole('menuitemradio', { name: /^Whole space/ }).click();
  await expect(page.locator('#share .msg')).toHaveText('Only the owner of the board changes who gets in.');
});

test('a viewer sees the list as text, without the search, the menus or Change', async ({ open, page }) => {
  await behind(page);
  await page.route('**/cloud/api/boards/checkout/people', (r) => r.fulfill({ json: { ...PEOPLE, role: 'viewer', invites: [] } }));
  await open('#/b/checkout');
  await page.click('#top #share-btn');
  await expect(page.locator('#share .person')).toHaveCount(3);
  await expect(page.locator('#share .add')).toHaveCount(0);
  await expect(page.locator('#share .person button')).toHaveCount(0);
  await expect(page.locator('#share .gen button')).toHaveCount(0);
});

test('Escape closes the popover and gives the focus back to Share', async ({ open, page }) => {
  await behind(page);
  await openShare(page, open);
  await expect(page.locator('#top #share-btn')).toHaveAttribute('aria-expanded', 'true');
  await page.keyboard.press('Escape');
  await expect(page.locator('#share')).toHaveCount(0);
  await expect(page.locator('#top #share-btn')).toBeFocused();
});

/**
 * Answers the Cloud's own `/api/cloud` as it does for Ana Souza, owner of the space Casa (the avatar menu, no boards nor sync state), `POST /api/cloud/logout` with `{signed: false}`, and serves a stand-in for the Cloud's sign-in page at `/cloud/`.
 * @param {import('@playwright/test').Page} page
 */
async function account(page) {
  await page.route('**/api/cloud', (r) => r.fulfill({ json: {
    signed: true,
    account: { name: 'Ana Souza', email: 'ana@x.test', photo: null, space: 'Casa', role: 'owner', agents: 2 },
    links: { account: 'https://c.example.test/cloud/#/conta', agents: 'https://c.example.test/cloud/#/agentes', teams: 'https://c.example.test/cloud/#/times', panel: 'https://c.example.test/cloud/#/pessoas' },
  } }));
  await page.route('**/api/cloud/logout', (r) => r.fulfill({ json: { signed: false } }));
  await page.route('**/cloud/', (r) => r.fulfill({ contentType: 'text/html', body: '<title>AnyBoard Cloud</title>' }));
}

test('behind the Cloud, Sign out in the avatar menu goes to the Cloud sign-in page', async ({ open, page }) => {
  await behind(page);
  await account(page);
  await open('#/');
  await page.click('#profile');
  await page.getByRole('menuitem', { name: 'Sign out' }).click();
  await page.waitForURL(/\/cloud\/$/);
  expect(await page.title()).toBe('AnyBoard Cloud');
});

test('behind the Cloud, the Cloud tab of Settings offers no sync, only who is connected and Disconnect', async ({ open, page }) => {
  await behind(page);
  await account(page);
  await open('#/b/checkout');
  await page.click('#profile');
  await page.getByRole('menuitem', { name: 'Settings' }).click();
  await page.waitForSelector('#settings.on');
  await page.getByRole('tab', { name: 'Cloud' }).click();
  await expect(page.locator('#settings .who')).toHaveText(`Connected to ${new URL(page.url()).host}`);
  await expect(page.locator('#settings .hd')).toHaveCount(0);
  await expect(page.locator('#settings [role=switch]')).toHaveCount(0);
  await expect(page.locator('#settings button', { hasText: 'Try now' })).toHaveCount(0);
  await page.locator('#settings button', { hasText: 'Disconnect' }).click();
  await page.waitForURL(/\/cloud\/$/);
});

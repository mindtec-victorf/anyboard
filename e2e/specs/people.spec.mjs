import { test, expect } from '../fixtures.mjs';

const MIN = 60 * 1000;

/**
 * Returns the answer of the Cloud's `GET /cloud/api/me` for Ana Souza, in space Acme, who also belongs to space Casa.
 * @returns {object}
 */
const me = () => ({ user: { id: 1, email: 'ana@example.test', handle: 'ana', name: 'Ana Souza', photo: null }, space: 1, spaces: [{ id: 1, name: 'Acme', role: 'owner' }, { id: 2, name: 'Casa', role: 'owner' }], origin: 'https://c.example.test' });

/**
 * Returns the answer of the Cloud's `GET /cloud/api/space` for space Acme seen by Ana Souza with role `role`: Ana (owner of the space unless `role` says otherwise), Bruno Lima (admin), Carla Dias (member), Diego Reis (guest on checkout); team Produto with Bruno and Carla, editor on checkout; board checkout, which Ana administers, open to team Produto, Ana and Diego; board docs-site, also hers, private, with a pending e-mail invite of eva@example.test as viewer sent by Ana 5 minutes ago.
 * @param {string} role
 * @returns {object}
 */
const space = (role) => ({
  space: { id: 1, name: 'Acme', creators: 'members', board_access: 'invited' },
  role,
  members: [
    { id: 1, email: 'ana@example.test', handle: 'ana', name: 'Ana Souza', role: role === 'owner' ? 'owner' : role, photo: null, boards: null, joined: Date.now() - 60 * MIN },
    { id: 2, email: 'bruno@example.test', handle: 'bruno', name: 'Bruno Lima', role: 'admin', photo: null, boards: null, joined: Date.now() - 50 * MIN },
    { id: 3, email: 'carla@example.test', handle: 'carla', name: 'Carla Dias', role: 'member', photo: null, boards: null, joined: Date.now() - 40 * MIN },
    { id: 4, email: 'diego@example.test', handle: 'diego', name: 'Diego Reis', role: 'guest', photo: null, boards: ['checkout'], joined: Date.now() - 2 * MIN },
  ],
  teams: [{ id: 1, name: 'Produto', members: [2, 3] }],
  boards: [
    { board: 'checkout', role: 'admin', agents: 0, rule: null, access: 'invited', people: 4, grants: [{ kind: 'team', subject: 1, role: 'editor' }, { kind: 'user', subject: 1, role: 'admin' }, { kind: 'user', subject: 4, role: 'viewer' }], invites: [] },
    { board: 'docs-site', role: 'admin', agents: 0, rule: null, access: 'invited', people: 2, grants: [{ kind: 'user', subject: 1, role: 'admin' }], invites: [{ email: 'eva@example.test', role: 'viewer', by: 1, sent: Date.now() - 5 * MIN, expires: Date.now() + 7 * 1440 * MIN }] },
  ],
  keys: [],
  apps: [],
});

/**
 * Returns the answer of `GET /api/cloud` for Ana Souza signed in with role `role` in space Acme.
 * @param {string} role
 * @returns {object}
 */
const status = (role) => ({
  cloud: 'https://c.example.test', signed: true, connecting: false, start: null, opens: true, error: null, failed: 0, key: '', boards: [],
  account: { name: 'Ana Souza', email: 'ana@example.test', photo: null, space: 'Acme', role, agents: 0 },
  links: { account: 'https://c.example.test/cloud/#/conta', agents: 'https://c.example.test/cloud/#/agentes', teams: `https://c.example.test/cloud/#/${['owner', 'admin'].includes(role) ? 'times' : 'acesso'}`, panel: ['owner', 'admin'].includes(role) ? 'https://c.example.test/cloud/#/pessoas' : null },
});

/**
 * Puts a fake Cloud behind the page at `prefix` (`/api/cloud/api/` for the local app, `/cloud/api/` behind the Cloud) for Ana Souza with role `role` in space Acme (see `space`), and answers `GET /api/cloud` as signed in. With `signed: false` every route answers 401 `{signed: false}`. `POST teams` answers `{id: 9}`, `POST boards/<b>/invites` the link `https://c.example.test/cloud/#/convite/LINK`, `POST boards/<b>/people` `{pending: true, url, mailed: true}`, every other POST 204. Every request to the prefix lands in the returned list as {method, path, body}, the body parsed from JSON.
 * @param {import('@playwright/test').Page} page
 * @param {{prefix?: string, role?: string, signed?: boolean}} [o]
 * @returns {Promise<{method: string, path: string, body: any}[]>}
 */
async function cloud(page, { prefix = LOCAL, role = 'owner', signed = true } = {}) {
  const calls = [];
  await page.route('**/api/cloud', (r) => r.fulfill({ json: signed ? status(role) : { cloud: 'https://c.example.test', signed: false, connecting: false, start: null, opens: true, error: null, failed: 0, key: '', boards: [] } }));
  await page.route(`**${prefix}**`, (r) => {
    const q = r.request();
    const path = decodeURIComponent(new URL(q.url()).pathname.slice(prefix.length));
    const post = q.method() === 'POST';
    calls.push({ method: q.method(), path, body: post ? JSON.parse(q.postData() || 'null') : null });
    if (!signed) return r.fulfill({ status: 401, json: { error: 'not signed in to the Cloud', signed: false } });
    if (post && path === 'teams') return r.fulfill({ status: 201, json: { id: 9 } });
    if (post && path.endsWith('/invites')) return r.fulfill({ json: { url: 'https://c.example.test/cloud/#/convite/LINK' } });
    if (post && path.endsWith('/people')) return r.fulfill({ json: { pending: true, url: 'https://c.example.test/cloud/#/convite/AGAIN', mailed: true } });
    if (post) return r.fulfill({ status: 204 });
    if (path === 'me') return r.fulfill({ json: me() });
    if (path === 'space') return r.fulfill({ json: space(role) });
    return r.fulfill({ status: 404, json: {} });
  });
  return calls;
}

/** Says the page runs behind the Cloud, as `/api/config` does there. */
async function behind(page) {
  await page.route('**/api/config', async (r) => {
    const res = await r.fetch();
    r.fulfill({ response: res, json: { ...(await res.json()), behind: true } });
  });
}

/**
 * Opens the avatar menu and picks `item`.
 * @param {import('@playwright/test').Page} page
 * @param {string|RegExp} item
 */
async function pick(page, item) {
  await page.click('#profile');
  await page.getByRole('menuitem', { name: item }).click();
}

/**
 * Keeps the pointer pressed on `button` for 1.8 s, longer than the 1.6 s a hold button asks.
 * @param {import('@playwright/test').Page} page
 * @param {import('@playwright/test').Locator} button
 */
async function hold(page, button) {
  await button.hover();
  await page.mouse.down();
  await page.waitForTimeout(1800);
  await page.mouse.up();
}

/**
 * Returns the POSTs among `calls`, as [path, body].
 * @param {{method: string, path: string, body: any}[]} calls
 */
const posts = (calls) => calls.filter((c) => c.method === 'POST').map((c) => [c.path, c.body]);

const LOCAL = '/api/cloud/api/';
const BEHIND = '/cloud/api/';

test('Management panel opens People inside the page: the members with their teams and roles, and the side menu of the space', async ({ open, page }) => {
  await cloud(page);
  const tabs = [];
  page.context().on('page', (p) => tabs.push(p));
  await open('#/b/checkout');
  await pick(page, 'Management panel');
  const w = page.locator('#conta');
  await expect(w.locator('section h1')).toHaveText('People');
  await expect(w.locator('aside a')).toHaveText(['My account', 'People', 'Teams', 'Board access', 'Agents and keys', /Casa$/, 'New space', 'Sign out']);
  await expect(w.locator('aside a.on')).toHaveText('People');
  await expect(w.locator('aside .sec')).toHaveText(['Account', 'Space Acme', 'Switch space']);
  await expect(w.locator('.tabs a')).toHaveText([/^Members\s*3$/, /^Guests\s*2$/]);
  await expect(w.locator('section th')).toHaveText(['User', 'Teams', 'Agents', 'Role']);
  await expect(w.locator('tbody tr')).toHaveCount(3);
  await expect(w.locator('tbody tr', { hasText: 'Ana Souza' })).toContainText('Space owner');
  await expect(w.locator('tbody tr', { hasText: 'Ana Souza' }).locator('button.sel')).toHaveCount(0);
  await expect(w.locator('tbody tr', { hasText: 'Bruno Lima' }).locator('.tag')).toHaveText('Produto');
  await expect(w.locator('tbody tr', { hasText: 'Bruno Lima' }).locator('button.sel')).toHaveText('Admin');
  await expect(w.locator('tbody tr', { hasText: 'Diego Reis' })).toHaveCount(0);
  await w.getByPlaceholder('Search by name or e-mail').fill('carla');
  await expect(w.locator('tbody tr', { hasText: 'Bruno Lima' })).toBeHidden();
  await expect(w.locator('tbody tr', { hasText: 'Carla Dias' })).toBeVisible();
  expect(tabs).toEqual([]);
});

test('the role menu of a member changes the role in the space and removing asks to hold the button', async ({ open, page }) => {
  const calls = await cloud(page);
  await open('#/');
  await pick(page, 'Management panel');
  const row = page.locator('#conta tbody tr', { hasText: 'Bruno Lima' });
  await row.locator('button.sel').click();
  const menu = page.locator('#ctx-menu');
  await expect(menu.locator('[role=menuitemradio]')).toHaveText([/^Admin/, /^Member/, /^Guest/]);
  await expect(menu.locator('[role=menuitemradio][aria-checked=true]')).toContainText('Admin');
  await menu.locator('[role=menuitemradio]', { hasText: /^Member/ }).click();
  await expect.poll(() => posts(calls)).toEqual([['members/2', { role: 'member' }]]);
  await row.locator('button.sel').click();
  await page.locator('#ctx-menu').getByRole('menuitem', { name: /Remove from space/ }).click();
  const d = page.getByRole('dialog', { name: 'Remove Bruno Lima from the space?' });
  await expect(d).toContainText('bruno@example.test · Produto');
  await d.getByRole('button', { name: 'Hold to remove' }).click();
  expect(posts(calls)).toHaveLength(1);
  await hold(page, d.getByRole('button', { name: 'Hold to remove' }));
  await expect.poll(() => posts(calls).at(-1)).toEqual(['members/2', { remove: true }]);
  await expect(d).toBeHidden();
});

test('Add members sends each e-mail with the role picked', async ({ open, page }) => {
  const calls = await cloud(page);
  await open('#/');
  await pick(page, 'Management panel');
  await page.locator('#conta').getByRole('button', { name: 'Add members' }).click();
  const d = page.getByRole('dialog', { name: 'Add members' });
  await d.getByLabel('E-mails').fill('fabio@example.test, gina@example.test');
  await d.getByRole('radio', { name: /^Guest/ }).check();
  await d.getByRole('button', { name: 'Add', exact: true }).click();
  await expect.poll(() => posts(calls)).toEqual([['members', { email: 'fabio@example.test', role: 'guest' }], ['members', { email: 'gina@example.test', role: 'guest' }]]);
  await expect(d).toBeHidden();
});

test('Guests lists the guests with their boards and the pending invites, and makes a member, resends and cancels', async ({ open, page }) => {
  const calls = await cloud(page);
  await open('#/b/checkout');
  await pick(page, 'Management panel');
  const w = page.locator('#conta');
  await w.locator('.tabs a', { hasText: 'Guests' }).click();
  await expect(w.locator('.tabs a.on')).toHaveText(/^Guests/);
  await expect(w.locator('section th')).toHaveText(['Guest', 'Boards', 'Status', '']);
  const guest = w.locator('tbody tr', { hasText: 'Diego Reis' });
  await expect(guest.locator('.tag')).toHaveText('Acme Checkout · v2 launch');
  await expect(guest).toContainText('Joined 2 min ago');
  const invite = w.locator('tbody tr', { hasText: 'eva@example.test' });
  await expect(invite).toContainText('Invite sent 5 min ago by Ana Souza');
  await expect(invite.locator('.tag')).toHaveText(['Docs site refresh', 'Pending']);
  await guest.getByRole('button', { name: 'Make member' }).click();
  await expect.poll(() => posts(calls)).toEqual([['members/4', { role: 'member' }]]);
  await invite.getByRole('button', { name: 'Resend' }).click();
  await expect.poll(() => posts(calls).at(-1)).toEqual(['boards/docs-site/people', { email: 'eva@example.test', role: 'viewer' }]);
  await expect(page.locator('#toast')).toHaveText('Invite resent');
  await invite.getByRole('button', { name: 'Cancel' }).click();
  await expect.poll(() => posts(calls).at(-1)).toEqual(['boards/docs-site/people', { email: 'eva@example.test', role: null }]);
  await expect(w.getByRole('button', { name: 'Copy board link' })).toBeEnabled();
});

test('Teams shows each team as a card and Create team sends the name and then each person picked', async ({ open, page }) => {
  const calls = await cloud(page);
  await open('#/');
  await pick(page, 'Spaces and teams');
  const w = page.locator('#conta');
  await expect(w.locator('section h1')).toHaveText('Teams');
  await expect(w.locator('aside a.on')).toHaveText('Teams');
  const card = w.locator('a.team', { hasText: 'Produto' });
  await expect(card).toContainText('2 people');
  await expect(card).toContainText('1 board');
  await expect(card.locator('.av')).toHaveCount(2);
  await w.getByRole('button', { name: 'Create team' }).click();
  const d = page.getByRole('dialog', { name: 'Create team' });
  await d.getByLabel('Name').fill('Dados');
  await d.getByRole('checkbox', { name: /Carla Dias/ }).check();
  await d.getByRole('button', { name: 'Create team' }).click();
  await expect.poll(() => posts(calls)).toEqual([['teams', { name: 'Dados' }], ['teams/9', { add: 3 }]]);
  await expect(d).toBeHidden();
});

test('a team shows its people and boards, takes people out and in, changes its role on a board, and holding the button deletes it', async ({ open, page }) => {
  const calls = await cloud(page);
  await open('#/');
  await pick(page, 'Spaces and teams');
  const w = page.locator('#conta');
  await w.locator('a.team', { hasText: 'Produto' }).click();
  await expect(w.locator('section .who.head b')).toHaveText('Produto');
  await expect(w.locator('section .who.head > div > span')).toHaveText('2 people');
  await expect(w.locator('section h2')).toHaveText(['People · 2', 'Boards · 1']);
  await w.locator('tr', { hasText: 'Bruno Lima' }).getByRole('button', { name: 'Take out of the team' }).click();
  await expect.poll(() => posts(calls)).toEqual([['teams/1', { remove: 2 }]]);
  await w.getByLabel('Person to add').selectOption({ label: 'Ana Souza · ana@example.test' });
  await w.getByRole('button', { name: 'Add person' }).click();
  await expect.poll(() => posts(calls).at(-1)).toEqual(['teams/1', { add: 1 }]);
  await w.locator('tr', { hasText: 'Acme Checkout' }).locator('select').selectOption('viewer');
  await expect.poll(() => posts(calls).at(-1)).toEqual(['boards/checkout/access', { kind: 'team', subject: 1, role: 'viewer' }]);
  await w.getByLabel('Board to open').selectOption('docs-site');
  await w.getByRole('button', { name: 'Give access to another board' }).click();
  await expect.poll(() => posts(calls).at(-1)).toEqual(['boards/docs-site/access', { kind: 'team', subject: 1, role: 'editor' }]);
  await hold(page, w.getByRole('button', { name: 'Hold to delete' }));
  await expect.poll(() => posts(calls).at(-1)).toEqual(['teams/1', { drop: true }]);
  await expect(w.locator('section h1')).toHaveText('Teams');
  await expect(w.locator('a.team')).toHaveCount(1);
});

test('Board access shows the two space settings and who opens each board, and Manage gives access and makes an invite link', async ({ open, page }) => {
  const calls = await cloud(page);
  await open('#/');
  await pick(page, 'Management panel');
  const w = page.locator('#conta');
  await w.locator('aside a', { hasText: 'Board access' }).click();
  await expect(w.locator('section h1')).toHaveText('Board access');
  await w.getByLabel('Who can create boards').selectOption('admins');
  await expect.poll(() => posts(calls)).toEqual([['space', { creators: 'admins' }]]);
  await w.getByLabel('Default access of a new board').selectOption('space');
  await expect.poll(() => posts(calls).at(-1)).toEqual(['space', { board_access: 'space' }]);
  await expect(w.locator('section h2')).toHaveText(['Boards · 2']);
  await expect(w.locator('section th')).toHaveText(['Board', 'Who opens', 'People', 'Agents', '']);
  const checkout = w.locator('tbody tr', { hasText: 'Acme Checkout' });
  await expect(checkout).toContainText('4 people · 1 team');
  await expect(checkout.locator('.tag')).toHaveText('Teams');
  await expect(w.locator('tbody tr', { hasText: 'Docs site refresh' }).locator('.tag')).toHaveText('Private');
  await checkout.getByRole('button', { name: 'Manage' }).click();
  await expect(w.locator('section .who.head b')).toHaveText('Acme Checkout · v2 launch');
  await expect(w.locator('section .who.head > div > span')).toHaveText('3 with access · 0 agents with an active key');
  await expect(w.locator('section h2')).toHaveText(['Who opens', 'Invite someone from outside']);
  await expect(w.locator('tbody tr')).toHaveCount(3);
  await expect(w.locator('tbody tr', { hasText: 'Diego Reis' }).locator('.tag')).toHaveText('Guest');
  await w.locator('tbody tr', { hasText: 'Team Produto' }).locator('select').selectOption('');
  await expect.poll(() => posts(calls).at(-1)).toEqual(['boards/checkout/access', { kind: 'team', subject: 1, role: null }]);
  await w.getByLabel('Who gets access').selectOption({ label: 'Carla Dias · carla@example.test' });
  await w.getByRole('button', { name: 'Give access' }).click();
  await expect.poll(() => posts(calls).at(-1)).toEqual(['boards/checkout/access', { kind: 'user', subject: 3, role: 'editor' }]);
  await w.getByRole('button', { name: 'Generate link' }).click();
  await expect.poll(() => posts(calls).at(-1)).toEqual(['boards/checkout/invites', { role: 'viewer' }]);
  await expect(w.locator('.kbox')).toContainText('https://c.example.test/cloud/#/convite/LINK');
});

test('a member of the space sees no People or Teams, and Board access shows the settings without changing them', async ({ open, page }) => {
  await cloud(page, { role: 'member' });
  await open('#/');
  await page.click('#profile');
  await expect(page.getByRole('menuitem', { name: 'Spaces and teams' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Management panel' })).toHaveCount(0);
  await page.getByRole('menuitem', { name: 'Spaces and teams' }).click();
  const w = page.locator('#conta');
  await expect(w.locator('section h1')).toHaveText('Board access');
  await expect(w.locator('aside a')).toHaveText(['My account', 'Board access', 'Agents and keys', /Casa$/, 'New space', 'Sign out']);
  await expect(w.locator('section .row select')).toHaveCount(0);
  await expect(w.locator('section .row', { hasText: 'Who can create boards' })).toContainText('Members and admins');
});

test('Switch space moves the account to the other space and New space creates one', async ({ open, page }) => {
  const calls = await cloud(page);
  await open('#/');
  await pick(page, 'Management panel');
  const w = page.locator('#conta');
  await w.locator('aside a', { hasText: 'Casa' }).click();
  await expect.poll(() => posts(calls)).toEqual([['spaces/2/use', {}]]);
  await expect.poll(() => calls.findLastIndex((c) => c.method === 'GET') > calls.findIndex((c) => c.method === 'POST')).toBe(true);
  await w.locator('aside a', { hasText: 'New space' }).click();
  await expect(w.locator('section h1')).toHaveText('New space');
  await w.getByPlaceholder('Space name').fill('Loja');
  await w.getByRole('button', { name: 'Create space' }).click();
  await expect.poll(() => posts(calls).at(-1)).toEqual(['spaces', { name: 'Loja' }]);
  await expect(w.locator('section h1')).toHaveText('Board access');
});

test('not connected, People invites to connect to the Cloud instead of showing data', async ({ open, page }) => {
  const calls = await cloud(page, { signed: false });
  await open('#/');
  await pick(page, 'My account');
  const w = page.locator('#conta');
  await expect(w.locator('aside a')).toHaveText(['My account', 'Agents and keys']);
  await expect(w.locator('.invite')).toContainText('Connect to the AnyBoard Cloud');
  expect(calls.every((c) => c.method === 'GET')).toBe(true);
});

test('behind the Cloud, People reads and writes the Cloud routes of the page origin and never the local copy', async ({ open, page }) => {
  await behind(page);
  const calls = await cloud(page, { prefix: BEHIND });
  const local = [];
  page.on('request', (r) => { if (r.url().includes(LOCAL)) local.push(r.url()); });
  await open('#/');
  await pick(page, 'Management panel');
  const row = page.locator('#conta tbody tr', { hasText: 'Carla Dias' });
  await row.locator('button.sel').click();
  await page.locator('#ctx-menu [role=menuitemradio]', { hasText: /^Admin/ }).click();
  await expect.poll(() => posts(calls)).toEqual([['members/3', { role: 'admin' }]]);
  expect(local).toEqual([]);
});

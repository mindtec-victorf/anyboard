import { test, expect } from '../fixtures.mjs';

const ME = { user: { id: 1, email: 'ana@x.test', handle: 'ana', name: 'Ana Souza', photo: null }, space: 1, spaces: [{ id: 1, name: 'Casa', role: 'owner' }], origin: 'https://c.example.test' };
const HOUR = 3600 * 1000;

/**
 * Returns the answer of the Cloud's `GET /cloud/api/space` for Ana Souza, owner of the space Casa and admin of board checkout: with `keys`, the active key claude-notebook (all her boards, used an hour ago) and the revoked key ci-bot; without, no key at all.
 * @param {boolean} keys
 */
const space = (keys) => ({
  space: { id: 1, name: 'Casa', creators: 'members', board_access: 'invited' },
  role: 'owner',
  members: [{ id: 1, email: 'ana@x.test', handle: 'ana', name: 'Ana Souza', role: 'owner', photo: null }],
  teams: [],
  boards: [{ board: 'checkout', role: 'admin', agents: 1, rule: null, access: 'invited', people: 1, grants: [], invites: [] }],
  keys: keys ? [
    { id: 1, name: 'claude-notebook', prefix: 'ab_live_Qz0T', boards: '*', created: Date.now() - 2 * HOUR, last_used: Date.now() - HOUR, revoked: null },
    { id: 2, name: 'ci-bot', prefix: 'ab_live_i9LI', boards: ['checkout'], created: Date.now() - 2 * HOUR, last_used: Date.now() - 2 * HOUR, revoked: Date.now() - HOUR },
  ] : [],
  apps: [],
});

const STATUS = {
  cloud: 'https://c.example.test', signed: true, connecting: false, start: null, opens: true, error: null, failed: 0, key: '', boards: [],
  account: { name: 'Ana Souza', email: 'ana@x.test', photo: null, space: 'Casa', role: 'owner', agents: 1 },
  links: { account: 'https://c.example.test/cloud/#/conta', agents: 'https://c.example.test/cloud/#/agentes', teams: 'https://c.example.test/cloud/#/times', panel: 'https://c.example.test/cloud/#/pessoas' },
};

/**
 * Puts a fake Cloud behind the page at `prefix` (`/api/cloud/api/` for the local app, `/cloud/api/` behind the Cloud) and answers `GET /api/cloud` with `status`. `reconnect` answers every route with 401 `{signed: true, reconnect: true}`, as the local server does when the login of this machine lacks the account scope. Reads of `me` and `space` answer as the Cloud does for Ana Souza (see `space`); `pending` first answers each read once with 503 `{pending: true}`, as the local copy does before its first read; `signed: false` answers every route with 401 `{signed: false}`. `POST keys` answers the new key `ab_live_SECRET123`; every other POST answers 204. Every request to the prefix lands in the returned list as {method, path, type, xboard}.
 * @param {import('@playwright/test').Page} page
 * @param {{prefix: string, status?: object, keys?: boolean, pending?: boolean, signed?: boolean, reconnect?: boolean}} o
 * @returns {Promise<{method: string, path: string, type: string, xboard: string|undefined, body: string|null}[]>}
 */
async function cloud(page, { prefix, status = STATUS, keys = true, pending = false, signed = true, reconnect = false }) {
  const calls = [];
  const waited = new Set();
  await page.route('**/api/cloud', (r) => r.fulfill({ json: status }));
  await page.route(`**${prefix}**`, (r) => {
    const q = r.request();
    const path = new URL(q.url()).pathname.slice(prefix.length);
    calls.push({ method: q.method(), path, type: q.headers()['content-type'], xboard: q.headers()['x-board'], body: q.method() === 'POST' && !path.endsWith('photo') ? q.postData() : null });
    if (!signed) return r.fulfill({ status: 401, json: { error: 'not signed in to the Cloud', signed: false } });
    if (reconnect) return r.fulfill({ status: 401, json: { error: 'the login of this machine has no account scope', signed: true, reconnect: true } });
    if (q.method() === 'POST') return path === 'keys' ? r.fulfill({ json: { id: 3, key: 'ab_live_SECRET123' } }) : r.fulfill({ status: 204 });
    if (pending && !waited.has(path)) {
      waited.add(path);
      return r.fulfill({ status: 503, json: { error: 'reading', signed: true, pending: true } });
    }
    if (path === 'me') return r.fulfill({ json: ME });
    if (path === 'space') return r.fulfill({ json: space(keys) });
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

const LOCAL = '/api/cloud/api/';
const BEHIND = '/cloud/api/';

test('My account opens inside the page, from the local copy, with the photo, name, space, e-mail, the agents and the message for Claude Code', async ({ open, page }) => {
  const calls = await cloud(page, { prefix: LOCAL });
  const tabs = [];
  page.context().on('page', (p) => tabs.push(p));
  await open('#/b/checkout');
  await pick(page, 'My account');
  const w = page.locator('#conta');
  await expect(w).toBeVisible();
  await expect(w.locator('section h1')).toHaveText('My account');
  await expect(w.locator('aside a.on')).toHaveText('My account');
  await expect(w.locator('aside .me')).toContainText('Ana Souza');
  await expect(w.locator('aside .me')).toContainText('ana@x.test');
  await expect(w.locator('section .who.head b')).toHaveText('Ana Souza');
  await expect(w.locator('section .who.head span:not(.av)')).toHaveText('Space owner · space Casa');
  await expect(w.locator('section .ph[aria-label="Change the profile photo"]')).toBeVisible();
  await expect(w.locator('section .row', { hasText: /^E-mail/ })).toContainText('ana@x.test');
  await expect(w.locator('section h2')).toHaveText(['Sign in', 'My agents', 'Connect Claude Code']);
  await expect(w.locator('section .row', { hasText: 'claude-notebook' })).toContainText('all your boards');
  await expect(w.locator('section .row', { hasText: 'ci-bot' })).toHaveCount(0);
  await expect(w.locator('section .kbox.prose')).toContainText('https://c.example.test/setup');
  expect(tabs).toEqual([]);
  expect(calls.map((c) => c.path)).toEqual(expect.arrayContaining(['me', 'space']));
  expect(page.url()).toContain('#/b/checkout');
});

test('the account window closes with its X and with Escape', async ({ open, page }) => {
  await cloud(page, { prefix: LOCAL });
  await open('#/');
  await pick(page, 'My account');
  await expect(page.locator('#conta')).toBeVisible();
  await page.locator('#conta .shut').click();
  await expect(page.locator('#conta')).toBeHidden();
  await pick(page, 'My account');
  await expect(page.locator('#conta')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.locator('#conta')).toBeHidden();
});

test('Agents lists the keys with what each may do, the key prefix and the revoked one, and the side menu switches between the two screens', async ({ open, page }) => {
  await cloud(page, { prefix: LOCAL });
  await open('#/');
  await pick(page, /^Connected agents/);
  const w = page.locator('#conta');
  await expect(w.locator('section h1')).toHaveText('Agents and keys');
  await expect(w.locator('aside a.on')).toHaveText('Agents and keys');
  await expect(w.locator('section table th')).toHaveText(['Agent', 'Owner', 'Can', 'Key', 'Last used', '']);
  const live = w.locator('tbody tr', { hasText: 'claude-notebook' });
  await expect(live.locator('.tag.t-agent')).toHaveText('Edit');
  await expect(live.locator('code.k')).toHaveText('ab_live_Qz0T…');
  await expect(live.getByRole('button', { name: 'Revoke' })).toBeVisible();
  await expect(w.locator('tbody tr', { hasText: 'ci-bot' }).locator('.tag.t-red')).toHaveText('Revoked');
  await expect(w.locator('section h2')).toHaveText(['Rules']);
  await w.getByPlaceholder('Search agent').fill('ci');
  await expect(live).toBeHidden();
  await w.locator('aside a', { hasText: 'My account' }).click();
  await expect(w.locator('section h1')).toHaveText('My account');
});

test('with no key, Agents says so', async ({ open, page }) => {
  await cloud(page, { prefix: LOCAL, keys: false });
  await open('#/');
  await pick(page, /^Connected agents/);
  await expect(page.locator('#conta tbody')).toHaveText('No keys yet.');
  await page.locator('#conta aside a', { hasText: 'My account' }).click();
  await expect(page.locator('#conta section .row', { hasText: 'No agent with an active key.' }).getByRole('button', { name: 'Create key' })).toBeVisible();
});

test('Create key sends the name and boards to the Cloud and shows the new key once, in the dialog that made it', async ({ open, page }) => {
  const calls = await cloud(page, { prefix: LOCAL });
  await open('#/');
  await pick(page, /^Connected agents/);
  await page.locator('#conta').getByRole('button', { name: 'Create key' }).click();
  const d = page.getByRole('dialog', { name: 'Create key' });
  await d.getByLabel('Agent name').fill('laptop');
  await d.getByRole('button', { name: 'Create key' }).click();
  const made = page.getByRole('dialog', { name: 'laptop can sign in' });
  await expect(made.locator('.kcmd code')).toHaveText('claude mcp add --scope user anyboard https://c.example.test/mcp --header "Authorization: Bearer ab_live_SECRET123"');
  await expect(made.getByRole('button', { name: 'Copy only the key' })).toBeVisible();
  await expect(made.locator('.kscope')).toContainText('Owner: Ana Souza');
  const post = calls.find((c) => c.method === 'POST');
  expect(post).toMatchObject({ path: 'keys', xboard: '1' });
  expect(JSON.parse(post.body)).toEqual({ name: 'laptop', boards: '*' });
  await made.getByRole('button', { name: 'Done' }).click();
  await expect(made).toBeHidden();
  await expect(page.locator('body')).not.toContainText('ab_live_SECRET123');
});

test('Revoke stops a key on the Cloud', async ({ open, page }) => {
  const calls = await cloud(page, { prefix: LOCAL });
  await open('#/');
  await pick(page, /^Connected agents/);
  await page.locator('#conta tbody tr', { hasText: 'claude-notebook' }).getByRole('button', { name: 'Revoke' }).click();
  await expect.poll(() => calls.filter((c) => c.method === 'POST').map((c) => c.path)).toEqual(['keys/1/revoke']);
});

test('the photo button sends the chosen image to the Cloud as the profile photo', async ({ open, page }) => {
  const calls = await cloud(page, { prefix: LOCAL });
  await open('#/');
  await pick(page, 'My account');
  const chooser = page.waitForEvent('filechooser');
  await page.locator('#conta .ph').click();
  await (await chooser).setFiles({ name: 'me.png', mimeType: 'image/png', buffer: Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64') });
  await expect.poll(() => calls.find((c) => c.method === 'POST')).toMatchObject({ path: 'me/photo', type: 'image/png', xboard: '1' });
});

test('while the local copy reads the Cloud for the first time, the window waits and then shows the account', async ({ open, page }) => {
  await cloud(page, { prefix: LOCAL, pending: true });
  await open('#/');
  await pick(page, 'My account');
  await expect(page.locator('#conta section .who.head b')).toHaveText('Ana Souza', { timeout: 5000 });
});

test('not connected, the avatar menu still offers My account and Agents, and both invite to connect to the Cloud instead of showing data', async ({ open, page }) => {
  const calls = await cloud(page, { prefix: LOCAL, signed: false, status: { cloud: 'https://c.example.test', signed: false, connecting: false, start: null, opens: true, error: null, failed: 0, key: '', boards: [] } });
  let login = 0;
  await page.route('**/api/cloud/login', (r) => { login += 1; r.fulfill({ json: { cloud: 'https://c.example.test', signed: false, connecting: true, start: null, opens: true, boards: [] } }); });
  await open('#/');
  await pick(page, 'My account');
  const w = page.locator('#conta');
  await expect(w.locator('section h1')).toHaveText('My account');
  await expect(w.locator('.invite')).toContainText('Connect to the AnyBoard Cloud');
  await expect(w.locator('section .who.head')).toHaveCount(0);
  await w.locator('aside a', { hasText: 'Agents and keys' }).click();
  await expect(w.locator('section h1')).toHaveText('Agents and keys');
  await expect(w.locator('.invite')).toBeVisible();
  await expect(w.locator('table')).toHaveCount(0);
  await w.locator('.invite').getByRole('button', { name: 'Connect to the Cloud' }).click();
  await expect.poll(() => login).toBe(1);
  await expect(page.locator('#settings.on')).toBeVisible();
  expect(calls.every((c) => c.method === 'GET')).toBe(true);
});

test('signed in with a login that lacks the account scope, the window invites to connect again and Sign in again starts the sign-in', async ({ open, page }) => {
  const calls = await cloud(page, { prefix: LOCAL, reconnect: true });
  let login = 0;
  await page.route('**/api/cloud/login', (r) => { login += 1; r.fulfill({ json: { ...STATUS, connecting: true } }); });
  await open('#/');
  await pick(page, 'My account');
  const invite = page.locator('#conta .invite');
  await expect(invite).toContainText('Connect to the Cloud again');
  await expect(page.locator('#conta section .who.head')).toHaveCount(0);
  await invite.getByRole('button', { name: 'Sign in again' }).click();
  await expect.poll(() => login).toBe(1);
  await expect(page.locator('#settings.on')).toBeVisible();
  expect(calls.every((c) => c.method === 'GET')).toBe(true);
});

test('behind the Cloud, My account reads the Cloud routes of the page origin and never the local copy', async ({ open, page }) => {
  await behind(page);
  const calls = await cloud(page, { prefix: BEHIND });
  const local = [];
  page.on('request', (r) => { if (r.url().includes(LOCAL)) local.push(r.url()); });
  await open('#/b/checkout');
  await pick(page, 'My account');
  await expect(page.locator('#conta section .who.head b')).toHaveText('Ana Souza');
  await page.locator('#conta aside a', { hasText: 'Agents and keys' }).click();
  await page.locator('#conta tbody tr', { hasText: 'claude-notebook' }).getByRole('button', { name: 'Revoke' }).click();
  await expect.poll(() => calls.filter((c) => c.method === 'POST').map((c) => c.path)).toEqual(['keys/1/revoke']);
  expect(calls.map((c) => c.path)).toEqual(expect.arrayContaining(['me', 'space']));
  expect(local).toEqual([]);
});

test('behind the Cloud with the session gone, the window invites to sign in again on the Cloud', async ({ open, page }) => {
  await behind(page);
  await cloud(page, { prefix: BEHIND, signed: false });
  await page.route('**/cloud/', (r) => r.fulfill({ contentType: 'text/html', body: '<title>AnyBoard Cloud</title>' }));
  await open('#/');
  await pick(page, 'My account');
  const invite = page.locator('#conta .invite');
  await expect(invite).toContainText('Sign in to the AnyBoard Cloud');
  await invite.getByRole('button', { name: 'Sign in' }).click();
  await page.waitForURL(/\/cloud\/$/);
});

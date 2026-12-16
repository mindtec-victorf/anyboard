import { createServer } from 'node:http';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test, expect, seedHome } from '../fixtures.mjs';

/**
 * Opens the Settings side panel from the avatar menu.
 * @param {import('@playwright/test').Page} page
 */
const settings = async (page) => {
  await page.click('#profile');
  await page.getByRole('menuitem', { name: 'Settings' }).click();
};

test('signed out, Settings in the avatar menu opens the Settings side panel on Cloud with the four tabs, Connect to the Cloud and no indicator', async ({ open, page }) => {
  await open('#/b/checkout');
  await expect(page.locator('#cloud-sync')).toHaveCount(0);
  await settings(page);
  await page.waitForSelector('#settings.on');
  await expect(page.locator('#settings .dbar .ttl')).toHaveText('Settings');
  await expect(page.locator('#settings [role=tab]')).toHaveText(['General', 'Appearance', 'Cloud', 'Agents']);
  await expect(page.getByRole('tab', { name: 'Cloud' })).toHaveAttribute('aria-selected', 'true');
  await expect(page.locator('#settings .fld .v')).toHaveText('https://anyboard.ocerne.org');
  await expect(page.locator('#settings button.btn', { hasText: 'Connect to the Cloud' })).toBeVisible();
  await expect(page.locator('#cloud.on')).toHaveCount(0);
  await expect(page.locator('.veil.on')).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(page.locator('#settings.on')).toHaveCount(0);
});

test('the other tabs show the language and data folder, the theme switch and how to connect an agent', async ({ open, page, base }) => {
  await open('#/b/checkout');
  await settings(page);
  await page.getByRole('tab', { name: 'General' }).click();
  await expect(page.locator('#settings .hd')).toHaveText(['Language', 'Data folder']);
  await expect(page.locator('#settings .fld .v').first()).toHaveText('en');
  await page.getByRole('tab', { name: 'Appearance' }).click();
  await page.getByRole('radio', { name: 'Dark' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await expect(page.getByRole('radio', { name: 'Dark' })).toHaveAttribute('aria-checked', 'true');
  await page.getByRole('radio', { name: 'Light' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  await page.getByRole('tab', { name: 'Agents' }).click();
  await expect(page.locator('#settings .fld .v').last()).toHaveText(`${base}/mcp`);
});

const PHOTO = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';

test('signed in, the account shows with its photo, a board switched on syncs, the indicator says Synced and Disconnect, under Advanced, signs out', async ({ home, open, page }) => {
  const cloud = createServer((req, res) => {
    req.resume();
    req.on('end', () => {
      const signed = req.headers.authorization === 'Bearer ab_oat_e2e';
      const me = req.method === 'GET' && req.url === '/api/me';
      const ok = signed && (me || req.url.startsWith('/api/sync/'));
      res.writeHead(ok ? 200 : 401, { 'Content-Type': 'application/json' });
      res.end(!ok ? '{}' : me ? JSON.stringify({ name: 'Ana Souza', email: 'ana@x.com', photo: PHOTO, spaces: [1] }) : '{"seq":0,"cards":[]}');
    });
  });
  await new Promise((ok) => cloud.listen(0, '127.0.0.1', ok));
  const url = `http://127.0.0.1:${cloud.address().port}`;
  writeFileSync(join(home.env.DEVBOARD_HOME, 'cloud.json'), JSON.stringify({
    url, client_id: 'c1', token_endpoint: `${url}/oauth/token`, access_token: 'ab_oat_e2e', refresh_token: 'ab_ort_e2e', expires_at: Math.floor(Date.now() / 1000) + 3600,
  }));
  try {
    await open('#/b/checkout');
    await settings(page);
    await page.waitForSelector('#settings.on');
    await expect(page.locator('#settings .acc')).toHaveCount(0);
    await expect(page.locator('#profile .mav img')).toHaveAttribute('src', PHOTO);
    await expect(page.locator('#settings .hd')).toHaveText(['Boards that sync', 'Cloud address', 'Person or agent key']);
    await expect(page.locator('#settings .adv')).not.toHaveAttribute('open', '');
    await expect(page.locator('#settings .fld .v.none')).toBeHidden();
    await expect(page.locator('#settings button', { hasText: 'Disconnect' })).toBeHidden();
    await page.locator('#settings .adv summary').click();
    await expect(page.locator('#settings .who')).toHaveText(`Connected to ${url.slice(7)}`);
    await expect(page.locator('#settings .fld .v.none')).toHaveText('No key: the app signs in with the browser login');
    const sw = page.getByRole('switch', { name: 'Acme Checkout · v2 launch' });
    await expect(sw).toHaveAttribute('aria-checked', 'false');
    await sw.click();
    await expect(page.getByRole('switch', { name: 'Acme Checkout · v2 launch' })).toHaveAttribute('aria-checked', 'true');
    const all = page.getByRole('switch', { name: 'Sync everything' });
    await expect(all).toHaveAttribute('aria-checked', 'false');
    await all.click();
    await expect(page.getByRole('switch', { name: 'Sync everything' })).toHaveAttribute('aria-checked', 'true');
    await expect(page.locator('#settings .bd.sub .tg.on')).toHaveCount(await page.locator('#settings .bd.sub').count());
    await expect(page.locator('#cloud-sync')).toHaveText('Synced');
    await expect(page.locator('#settings .stt b')).toHaveText('Everything matches the Cloud');
    await page.click('#cloud-sync');
    await expect(page.locator('#cloud .ti')).toContainText('Everything matches the Cloud');
    await expect(page.locator('#cloud .it', { hasText: 'Acme Checkout · v2 launch' })).toHaveCount(1);
    await page.click('#cloud .cl-lk');
    await expect(page.locator('#cloud.on')).toHaveCount(0);
    await expect(page.getByRole('tab', { name: 'Cloud' })).toHaveAttribute('aria-selected', 'true');
    await expect(page.locator('#settings .adv')).toHaveAttribute('open', '');
    await page.locator('#settings button', { hasText: 'Disconnect' }).click();
    await expect(page.locator('#settings button.btn', { hasText: 'Connect to the Cloud' })).toBeVisible();
    await expect(page.locator('#settings .acc')).toHaveCount(0);
    await expect(page.locator('#profile .mav img')).toHaveCount(0);
    await expect(page.locator('#cloud-sync')).toHaveCount(0);
    expect(await page.content()).not.toContain('ab_oat_e2e');
  } finally {
    cloud.close();
  }
});

const keyed = test.extend({
  home: async ({}, use) => {
    const h = seedHome();
    h.env.DEVBOARD_CLOUD_KEY = 'ab_e2esecretsecret7f3c';
    await use(h);
  },
});

keyed('signed in with an agent key, Cloud shows the key masked and never the whole key', async ({ home, open, page }) => {
  writeFileSync(join(home.env.DEVBOARD_HOME, 'cloud.json'), JSON.stringify({
    url: 'http://127.0.0.1:9', client_id: 'c1', token_endpoint: 'http://127.0.0.1:9/oauth/token', access_token: 'ab_oat_e2e', refresh_token: 'ab_ort_e2e', expires_at: Math.floor(Date.now() / 1000) + 3600,
  }));
  await open('#/b/checkout');
  await settings(page);
  await page.waitForSelector('#settings.on');
  await page.locator('#settings .adv summary').click();
  await expect(page.locator('#settings .fld .v').nth(1)).toHaveText(`ab_${'\u2022'.repeat(20)}7f3c`);
  expect(await page.content()).not.toContain('secret');
});

/**
 * Starts a fake Cloud whose consent page answers 200 with a marker, and returns its address and a stop function.
 * @returns {Promise<{ url: string, stop: () => void }>}
 */
async function consentCloud() {
  const srv = createServer((req, res) => {
    req.resume();
    const u = new URL(req.url, 'http://x');
    const json = (o) => { res.writeHead(200, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(o)); };
    if (u.pathname === '/.well-known/oauth-authorization-server') {
      const b = `http://127.0.0.1:${srv.address().port}`;
      return json({ issuer: b, authorization_endpoint: `${b}/oauth/authorize`, token_endpoint: `${b}/oauth/token`, registration_endpoint: `${b}/oauth/register` });
    }
    if (u.pathname === '/oauth/register') return json({ client_id: 'c1' });
    res.writeHead(200, { 'Content-Type': 'text/html' });
    res.end('<title>consent</title>');
  });
  await new Promise((ok) => srv.listen(0, '127.0.0.1', ok));
  return { url: `http://127.0.0.1:${srv.address().port}`, stop: () => srv.close() };
}

const cloudHome = test.extend({
  home: async ({}, use) => {
    const c = await consentCloud();
    const h = seedHome();
    h.env.DEVBOARD_CLOUD_URL = c.url;
    h.cloud = c;
    await use(h);
    c.stop();
  },
});

cloudHome('connect opens the consent in a new tab', async ({ open, page, context }) => {
  await open('#/b/checkout');
  await settings(page);
  await page.waitForSelector('#settings.on');
  const popup = context.waitForEvent('page');
  await page.locator('#settings button.btn', { hasText: 'Connect to the Cloud' }).click();
  const tab = await popup;
  await tab.waitForURL(/\/oauth\/authorize/);
  expect(await tab.evaluate(() => window.opener)).toBeNull();
});

cloudHome('connect shows the link when the popup is blocked', async ({ open, page }) => {
  await page.addInitScript(() => { window.open = () => null; });
  await open('#/b/checkout');
  await settings(page);
  await page.waitForSelector('#settings.on');
  await page.locator('#settings button.btn', { hasText: 'Connect to the Cloud' }).click();
  const link = page.locator('.dialog a.v');
  await expect(link).toBeVisible();
  await expect(link).toHaveAttribute('href', /^http:\/\/127\.0\.0\.1:\d+\//);
  await expect(page.locator('.dialog h3')).toHaveText('Sign in to AnyBoard Cloud');
});

cloudHome('canceling the wait closes the dialog and Connect works again', async ({ open, page }) => {
  await page.addInitScript(() => { window.open = () => null; });
  await open('#/b/checkout');
  await settings(page);
  await page.waitForSelector('#settings.on');
  await page.locator('#settings button.btn', { hasText: 'Connect to the Cloud' }).click();
  await expect(page.locator('.dialog a.v')).toBeVisible();
  await page.locator('.dialog button', { hasText: 'Cancel' }).click();
  await expect(page.locator('.veil.on')).toHaveCount(0);
  await expect(page.locator('#settings button.btn', { hasText: 'Connect to the Cloud' })).toBeEnabled();
  await expect(page.locator('#settings p.hint.err')).toHaveCount(0);
});

test('the cloud address is under Advanced', async ({ open, page }) => {
  await open('#/b/checkout');
  await settings(page);
  await page.waitForSelector('#settings.on');
  await expect(page.locator('#settings button.btn', { hasText: 'Connect to the Cloud' })).toBeVisible();
  await expect(page.locator('#settings .fld .v')).toBeHidden();
  await expect(page.locator('#settings .adv')).not.toHaveAttribute('open', '');
  await page.locator('#settings .adv summary').click();
  await expect(page.locator('#settings .fld .v')).toHaveText('https://anyboard.ocerne.org');
});

test('nothing is sent before signing in', async ({ open, page }) => {
  const outside = [];
  page.on('request', (r) => {
    if (!/^(http:\/\/127\.0\.0\.1[:/]|data:|blob:|about:)/.test(r.url())) outside.push(r.url());
  });
  await open('#/b/checkout');
  await settings(page);
  await page.waitForSelector('#settings.on');
  await page.getByRole('tab', { name: 'Agents' }).click();
  await page.getByRole('tab', { name: 'Cloud' }).click();
  await page.waitForTimeout(500);
  expect(outside).toEqual([]);
});

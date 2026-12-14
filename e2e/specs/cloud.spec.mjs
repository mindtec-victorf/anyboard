import { createServer } from 'node:http';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test, expect } from '../fixtures.mjs';

test('signed out, the gear opens the Cloud settings anchored under it with Connect to the Cloud and no indicator', async ({ open, page }) => {
  await open('#/b/checkout');
  await expect(page.locator('#cloud-sync')).toHaveCount(0);
  await page.click('#cloud-gear');
  await page.waitForSelector('#cloud.on');
  await expect(page.locator('#cloud .fld .v')).toHaveText('https://anyboard.ocerne.org');
  await expect(page.locator('#cloud button.btn', { hasText: 'Connect to the Cloud' })).toBeVisible();
  await expect(page.locator('.veil.on')).toHaveCount(0);
  const gear = await page.locator('#cloud-gear').boundingBox();
  const panel = await page.locator('#cloud').boundingBox();
  expect(Math.abs(panel.x + panel.width - (gear.x + gear.width))).toBeLessThan(2);
  expect(panel.y).toBeGreaterThan(gear.y + gear.height);
  await page.keyboard.press('Escape');
  await expect(page.locator('#cloud.on')).toHaveCount(0);
});

test('signed in, a board switched on syncs, the indicator says Synced and Disconnect signs out', async ({ home, open, page }) => {
  const cloud = createServer((req, res) => {
    req.resume();
    req.on('end', () => {
      const ok = req.url.startsWith('/api/sync/') && req.headers.authorization === 'Bearer ab_oat_e2e';
      res.writeHead(ok ? 200 : 401, { 'Content-Type': 'application/json' });
      res.end(ok ? '{"seq":0,"cards":[]}' : '{}');
    });
  });
  await new Promise((ok) => cloud.listen(0, '127.0.0.1', ok));
  const url = `http://127.0.0.1:${cloud.address().port}`;
  writeFileSync(join(home.env.DEVBOARD_HOME, 'cloud.json'), JSON.stringify({
    url, client_id: 'c1', token_endpoint: `${url}/oauth/token`, access_token: 'ab_oat_e2e', refresh_token: 'ab_ort_e2e', expires_at: Math.floor(Date.now() / 1000) + 3600,
  }));
  try {
    await open('#/b/checkout');
    await page.click('#cloud-gear');
    await page.waitForSelector('#cloud.on');
    await expect(page.locator('#cloud .who')).toHaveText(`Connected to ${url.slice(7)}`);
    const sw = page.getByRole('switch', { name: 'Acme Checkout · v2 launch' });
    await expect(sw).toHaveAttribute('aria-checked', 'false');
    await sw.click();
    await expect(page.getByRole('switch', { name: 'Acme Checkout · v2 launch' })).toHaveAttribute('aria-checked', 'true');
    await expect(page.locator('#cloud-sync')).toHaveText('Synced');
    await expect(page.locator('#cloud .stt b')).toHaveText('Everything matches the Cloud');
    await page.click('#cloud-sync');
    await expect(page.locator('#cloud .ti')).toContainText('Everything matches the Cloud');
    await expect(page.locator('#cloud .it')).toContainText('Acme Checkout · v2 launch');
    await page.click('#cloud .lk');
    await page.locator('#cloud button', { hasText: 'Disconnect' }).click();
    await expect(page.locator('#cloud button.btn', { hasText: 'Connect to the Cloud' })).toBeVisible();
    await expect(page.locator('#cloud-sync')).toHaveCount(0);
    expect(await page.content()).not.toContain('ab_oat_e2e');
  } finally {
    cloud.close();
  }
});

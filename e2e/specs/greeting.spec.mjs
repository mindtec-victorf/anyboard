import { test, expect } from '../fixtures.mjs';

const GREETING = /^(Good (morning|afternoon|evening))(, (.+))?$/;

/**
 * Puts the page behind a fake AnyBoard Cloud whose `GET /cloud/api/me` says `user`; every other route of `/cloud/api/` answers 404. Returns the list of Cloud paths the page asked for.
 * @param {import('@playwright/test').Page} page
 * @param {{name: string, handle: string}} user
 * @returns {Promise<string[]>}
 */
async function behind(page, user) {
  const asked = [];
  await page.route('**/api/config', async (r) => {
    const res = await r.fetch();
    r.fulfill({ response: res, json: { ...(await res.json()), behind: true } });
  });
  await page.route('**/cloud/api/**', (r) => {
    const path = new URL(r.request().url()).pathname.replace('/cloud/api/', '');
    asked.push(path);
    if (path === 'me') return r.fulfill({ json: { user: { id: 1, email: 'x@x.test', ...user }, space: 1, spaces: [], origin: 'https://c.example.test' } });
    return r.fulfill({ status: 404, json: {} });
  });
  return asked;
}

test('behind the Cloud the greeting of the home ends with the first word of the name', async ({ open, page }) => {
  const asked = await behind(page, { name: 'Ana Souza', handle: 'ana' });
  await open('#/');
  await expect(page.locator('#view .home .hero h2')).toHaveText(/^Good (morning|afternoon|evening), Ana$/);
  expect(asked.filter((p) => p === 'me')).toHaveLength(1);
});

test('behind the Cloud without a name the greeting uses the first part of the handle, capitalised', async ({ open, page }) => {
  await behind(page, { name: '', handle: 'maria.silva' });
  await open('#/');
  await expect(page.locator('#view .home .hero h2')).toHaveText(/^Good (morning|afternoon|evening), Maria$/);
});

test('on this computer the greeting has no name and no Cloud route is called', async ({ open, page }) => {
  const cloud = [];
  page.on('request', (r) => { if (r.url().includes('/cloud/api/')) cloud.push(r.url()); });
  await open('#/');
  await expect(page.locator('#view .home .hero h2')).toHaveText(GREETING);
  await expect(page.locator('#view .home .hero h2')).not.toContainText(',');
  expect(cloud).toEqual([]);
});

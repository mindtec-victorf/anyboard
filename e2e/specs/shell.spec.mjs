import { test, expect } from '../fixtures.mjs';

test('each route shows its root: home, a board with five columns, a card drawer over its board, and For you', async ({ open, page }) => {
  await open('#/');
  await expect(page.locator('#home')).toBeVisible();
  await open('#/b/checkout');
  await expect(page.locator('#board .col')).toHaveCount(5);
  await open('#/b/checkout/c/3');
  await page.waitForSelector('#drawer.on');
  await expect(page.locator('#board')).toBeVisible();
  await open('#/for-you');
  await expect(page.locator('#board.foryou')).toBeVisible();
});

test('the page uses the embedded Inter font and names the board in the tab title', async ({ open, page }) => {
  await open('#/b/checkout');
  expect(await page.title()).toContain('Acme Checkout');
  await page.evaluate('document.fonts.ready');
  expect(await page.evaluate("document.fonts.check('14px Inter')")).toBe(true);
});

test('icons of items have no background box; only the section icon (.sec-i) does', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.evaluate(() => {
    const m = document.createElement('div');
    m.innerHTML = '<span class="mi-i"></span><span class="fi-i"></span><span class="lk-i"></span><span class="sec-i"></span>';
    document.body.append(m);
  });
  const bg = (c) => page.evaluate((s) => getComputedStyle(document.querySelector(s)).backgroundColor, c);
  for (const c of ['.mi-i', '.fi-i', '.lk-i']) expect(await bg(c)).toBe('rgba(0, 0, 0, 0)');
  expect(await bg('.sec-i')).not.toBe('rgba(0, 0, 0, 0)');
});

const ITEMS = '#ctx-menu [role=menuitem]';

test('the avatar menu without an account offers Connect to the Cloud', async ({ open, page }) => {
  await open('#/');
  await page.click('#profile');
  await expect(page.locator('#ctx-menu .mwho > div > b')).toHaveText('This computer');
  await expect(page.locator(ITEMS)).toHaveText([/^My deadlines/, 'Connect to the Cloud', 'Settings']);
  await expect(page.locator('#ctx-menu .mseg button')).toHaveText(['Light', 'Dark']);
  const order = await page.locator('#ctx-menu').evaluate((m) => [...m.querySelectorAll('.mwho, [role=menuitem], .mtheme')].map((e) => e.className.includes('mwho') ? 'head' : e.className.includes('mtheme') ? 'theme' : e.textContent.trim()));
  expect(order).toEqual(['head', expect.stringMatching(/^My deadlines/), 'Connect to the Cloud', 'theme', 'Settings']);
  await expect(page.locator('#ctx-menu')).not.toContainText('Sign out');
});

test('the avatar menu with an account lists the Cloud items', async ({ open, page }) => {
  await page.route('**/api/cloud', (r) => r.fulfill({ json: {
    cloud: 'https://c.example.test', signed: true, connecting: false, start: null, opens: false, error: null, failed: 0, key: '', boards: [],
    account: { name: 'Ana Souza', email: 'ana@example.test', photo: null, space: 'Casa', role: 'owner', agents: 2 },
    links: { account: 'https://c.example.test/cloud/#/conta', agents: 'https://c.example.test/cloud/#/agentes', teams: 'https://c.example.test/cloud/#/times', panel: 'https://c.example.test/cloud/#/pessoas' },
  } }));
  await open('#/');
  await expect(page.locator('#profile .mav b')).toHaveText('AS');
  await page.click('#profile');
  await expect(page.locator('#ctx-menu .mwho > div > b')).toHaveText('Ana Souza');
  await expect(page.locator('#ctx-menu .mwho small')).toHaveText('Casa · Owner');
  await expect(page.locator(ITEMS)).toHaveText(['My account', /^Connected agents\s*2$/, 'Spaces and teams', 'Management panel', /^My deadlines/, 'Settings', 'Sign out']);
  await expect(page.locator('#ctx-menu .mtheme')).toContainText('Theme');
});

test('the theme switch in the menu changes the theme', async ({ open, page }) => {
  await open('#/');
  await page.click('#profile');
  await page.locator('#ctx-menu .mseg button', { hasText: 'Dark' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  expect(await page.evaluate(() => localStorage.getItem('devboard.theme'))).toBe('dark');
  await expect(page.locator('#ctx-menu .mseg button', { hasText: 'Dark' })).toHaveAttribute('aria-pressed', 'true');
});

test('the top bar has no loose theme or gear button', async ({ open, page }) => {
  await open('#/b/checkout');
  await expect(page.locator('#profile')).toBeVisible();
  await expect(page.locator('#top #cloud-gear')).toHaveCount(0);
  await expect(page.locator('#top button[aria-label="Light or dark theme"]')).toHaveCount(0);
  await expect(page.locator('#top .gear')).toHaveCount(0);
});

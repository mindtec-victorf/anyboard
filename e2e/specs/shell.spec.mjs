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
  await expect(page.locator('#para-voce')).toBeVisible();
  await page.click('#tb-board');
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
    links: { account: 'https://c.example.test/cloud/#/conta', agents: 'https://c.example.test/cloud/#/conta', teams: 'https://c.example.test/cloud/#/times', panel: 'https://c.example.test/cloud/#/pessoas' },
  } }));
  await open('#/');
  await expect(page.locator('#profile .mav b')).toHaveText('AS');
  await page.click('#profile');
  await expect(page.locator('#ctx-menu .mwho > div > b')).toHaveText('Ana Souza');
  await expect(page.locator('#ctx-menu .mwho small')).toHaveText('Casa · Owner');
  await expect(page.locator(ITEMS)).toHaveText(['My account', /^Computers and platforms\s*2$/, 'Spaces and teams', 'Management panel', /^My deadlines/, 'Settings', 'Sign out']);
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

test('the board name menu lists the recent boards', async ({ open, page }) => {
  await open('#/b/docs-site');
  await open('#/b/checkout');
  await page.click('#tb-name');
  const menu = page.locator('#ctx-menu');
  await expect(menu.getByPlaceholder('Search board…')).toBeVisible();
  await expect(menu.locator('.rec .mh')).toHaveText('Recent');
  await expect(menu.locator('.rec button')).toHaveText([/^Docs site refresh\s*just now$/]);
  await menu.getByPlaceholder('Search board…').fill('acme');
  await expect(menu.locator('.rec button')).toHaveText(['Acme Checkout · v2 launch']);
  await menu.getByPlaceholder('Search board…').fill('docs');
  await menu.locator('.rec button').click();
  await expect(page).toHaveURL(/#\/b\/docs-site$/);
});

test('For you has no Archive board in its menu', async ({ open, page }) => {
  await open('#/for-you');
  await page.click('#tb-name');
  const menu = page.locator('#ctx-menu');
  await expect(menu.getByPlaceholder('Search board…')).toBeVisible();
  await expect(page.locator('#ctx-menu > .mi .mi-l')).toHaveText(['Switch board', 'New board']);
  await expect(menu.getByText('Archive board')).toHaveCount(0);
  await expect(menu.getByText('Save board as template')).toHaveCount(0);
});

test('the home has a background picker', async ({ open, page }) => {
  await open('#/');
  await page.click('#tb-bg');
  const picker = page.locator('#picker');
  await expect(picker.locator('h4')).toHaveText('Background');
  await expect(picker.locator('.up')).toHaveCount(0);
  await picker.locator('.pg button').last().click();
  await expect(page.locator('#wA, #wB').first()).toBeAttached();
  expect(await page.evaluate(() => localStorage.getItem('devboard.home.bg'))).toContain('gradient');
});

test('the home background survives a reload', async ({ open, page }) => {
  await open('#/');
  await page.click('#tb-bg');
  await page.locator('#picker .pg button').last().click();
  await page.reload();
  await expect(page.locator('#home')).toBeVisible();
  await expect.poll(() => page.evaluate(() => [...document.querySelectorAll('#wA, #wB')].some((w) => w.style.backgroundImage.includes('linear-gradient(135deg, rgb(35, 42, 51)')))).toBe(true);
});

test('the top bar keeps what changes the screen on the left, the search in the middle and settings on the right', async ({ open, page }) => {
  await open('#/b/checkout');
  const x = async (sel) => (await page.locator(sel).boundingBox()).x;
  const order = ['#tb-name', '#tb-board', '#fbtn', '.search', '#links-btn', '#tb-arch', '.foryou-pill', '#profile'];
  const at = [];
  for (const sel of order) at.push(await x(sel));
  expect(at).toEqual([...at].sort((a, b) => a - b));
  const tops = await page.evaluate(() => ['#tb-name', '#fbtn'].map((s) => document.querySelector(s).closest('#top') !== null));
  expect(tops).toEqual([true, true]);
});

test('hovering a folder of the home shows a New board tile after its boards', async ({ open, page }) => {
  await open('#/');
  const ghost = page.locator('.tile.nb.hid').first();
  await expect(ghost).toHaveCSS('opacity', '0');
  await ghost.locator('xpath=ancestor::div[contains(@class,"fold")]').hover();
  await expect(ghost).toHaveCSS('opacity', '1');
  await ghost.click();
  await expect(page.locator('.tile.nb.hid').first()).toBeAttached();
  await expect(page.getByText('New board ·').first()).toBeVisible();
});

test('each signal dot of a card says only its own meaning', async ({ open, page }) => {
  await open('#/b/checkout');
  const dot = page.locator('.c[data-id="4"] .dots i').nth(2);
  await dot.hover();
  await expect(page.locator('[role=tooltip]')).toHaveText('State: Waiting for you');
});

test('at 320 px the top bar fits, with Today and the profile in sight and targets of 44 px', async ({ open, page }) => {
  await page.setViewportSize({ width: 320, height: 640 });
  await open('#/b/checkout');
  expect(await page.evaluate(() => document.querySelector('#top').scrollWidth <= 320)).toBe(true);
  for (const s of ['#tb-name', '#tb-more', '.foryou-pill', '#profile']) {
    const box = await page.locator(`#top ${s}`).boundingBox();
    expect(box.x + box.width).toBeLessThanOrEqual(320);
    expect(Math.min(box.width, box.height)).toBeGreaterThanOrEqual(44);
  }
  await page.click('#tb-more');
  await expect(page.locator('#ctx-menu')).toContainText('Filters');
});

test('archiving a board offers Undo, which brings it back', async ({ open, page }) => {
  await open('#/b/checkout');
  await page.click('#tb-name');
  await page.locator('#ctx-menu button', { hasText: 'Archive board' }).click();
  await page.locator('#toast button', { hasText: 'Undo' }).click();
  await expect(page.locator('#home')).toContainText('Acme Checkout');
});

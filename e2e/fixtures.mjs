import { test as base } from 'anye2e';
import { expect } from '@playwright/test';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

export const ROOT = resolve(import.meta.dirname, '..');
const BIN = process.env.DEVBOARD_BIN ?? join(ROOT, 'target', 'debug', process.platform === 'win32' ? 'devboard.exe' : 'devboard');
const HANDLED = /Failed to load resource: the server responded with a status of 4\d\d/;
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
export const SETTLED = "document.getAnimations().every(a => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)";

/**
 * Runs the devboard binary with `env` and returns its stdout; throws on a non-zero exit.
 * @param {Record<string, string>} env
 * @param {...string} args
 * @returns {string}
 */
export function cli(env, ...args) {
  const r = spawnSync(BIN, args, { env, encoding: 'utf-8' });
  if (r.status !== 0) throw new Error(`devboard ${args.join(' ')}: ${r.stderr}`);
  return r.stdout;
}

/**
 * Creates a data folder seeded with the demo boards (checkout with a file on card 3, which claude-main holds, and a request on card 4; docs-site; the archived poc), with the built-in photos served from a local folder of 1×1 images, and returns its environment and temp folder.
 * @returns {{ env: Record<string, string>, tmp: string }}
 */
export function seedHome() {
  const tmp = mkdtempSync(join(tmpdir(), 'anyboard-e2e-'));
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith('DEVBOARD_')));
  const photos = join(tmp, 'photos');
  mkdirSync(photos);
  const credits = JSON.parse(readFileSync(join(ROOT, 'skills', 'devboard', 'web', 'backgrounds', 'credits.json'), 'utf-8'));
  for (const c of credits) for (const w of ['1920', '600']) writeFileSync(join(photos, `${c.id.slice(1)}-${w}.jpg`), PNG);
  Object.assign(env, {
    DEVBOARD_HOME: join(tmp, 'home'),
    DEVBOARD_LANG: 'en',
    DEVBOARD_NOTIFY: '0',
    DEVBOARD_ROLLOUTS: join(tmp, 'no-rollouts'),
    DEVBOARD_BACKGROUNDS_URL: 'file:///' + photos.replaceAll('\\', '/').replace(/^\/+/, '') + '/{n}-{w}.jpg',
  });
  for (const [repo, board, title] of [['acme-checkout', 'checkout', 'Acme Checkout · v2 launch'], ['acme-docs', 'docs-site', 'Docs site refresh'], ['old-poc', 'poc', 'Old proof of concept']]) {
    mkdirSync(join(tmp, repo));
    cli(env, 'init', board, '--title', title, '--repo', join(tmp, repo));
    const seed = join(ROOT, 'docs', 'demo', `${board}.json`);
    if (existsSync(seed)) cli(env, 'apply', seed);
  }
  cli(env, 'archive', 'poc');
  cli(env, 'ask', '4', 'Which domain should the passkey use?', '--board', 'checkout', '--by', 'claude-main');
  cli(env, 'claim', '3', '--board', 'checkout', '--as', 'claude-main', '--note', 'tuning the threshold');
  cli(env, 'attach', '3', join(ROOT, 'docs', 'demo', 'fraud-checks-prd.md'), '--board', 'checkout');
  return { env, tmp };
}

/**
 * Starts `devboard serve` on `port` (0 for a free one) with `env` and resolves to its base URL and process once it prints its address; rejects when the process exits first, or kills it and rejects when no address comes within 10 s.
 * @param {Record<string, string>} env
 * @param {string} [port]
 * @returns {Promise<{ url: string, proc: import('node:child_process').ChildProcess }>}
 */
export function startServer(env, port = '0') {
  const proc = spawn(BIN, ['serve', '--port', port], { env, stdio: ['ignore', 'pipe', 'pipe'] });
  return new Promise((ok, fail) => {
    let out = '';
    const timer = setTimeout(() => { proc.kill(); fail(new Error(`devboard serve printed no address in 10 s: ${out}`)); }, 10_000);
    proc.stdout.on('data', (d) => {
      out += d;
      const m = out.match(/127\.0\.0\.1:(\d+)/);
      if (m) {
        clearTimeout(timer);
        ok({ url: `http://127.0.0.1:${m[1]}`, proc });
      }
    });
    proc.on('exit', (code) => { clearTimeout(timer); fail(new Error(`devboard serve exited (${code})`)); });
  });
}

/**
 * Returns the headers a write needs: X-Board and the key of the server at `base`, as `GET /api/config` gives it.
 * @param {string} base
 * @returns {Promise<Record<string, string>>}
 */
export async function writes(base) {
  return { 'X-Board': '1', 'X-Board-Key': (await (await fetch(`${base}/api/config`)).json()).key };
}

/**
 * Calls the server API (a POST with the headers of `writes` when `body` is given) and returns [status, parsed JSON].
 * @param {string} base
 * @param {string} path
 * @param {unknown} [body]
 * @returns {Promise<[number, any]>}
 */
export async function api(base, path, body) {
  const init = body === undefined ? {} : { method: 'POST', headers: { ...await writes(base), 'Content-Type': 'application/json' }, body: JSON.stringify(body) };
  const r = await fetch(base + path, init);
  const text = await r.text();
  return [r.status, text ? JSON.parse(text) : null];
}

/**
 * Waits until the page has asked the server for nothing for 1 s. A write shows on the page before the server confirms it, and the page draws again once it does; this returns after that second drawing.
 * @param {import('@playwright/test').Page} page
 */
export async function quiet(page) {
  let last = Date.now();
  const seen = () => { last = Date.now(); };
  page.on('request', seen);
  page.on('requestfinished', seen);
  while (Date.now() - last < 1000) await page.waitForTimeout(50);
  page.off('request', seen);
  page.off('requestfinished', seen);
}

/**
 * Drags `src` onto `dst` with real mouse steps (down, ten moves, up). It scrolls `dst` into view and waits until animations have finished; measures an element only once two readings 50 ms apart agree (up to 20 tries, else throws); presses on the middle of `src` and throws unless that point is over `src`; after the ten moves it measures `dst` again and, while the pointer is not over `dst` (the board scrolled or shifted during the drag), moves to the new point (up to 3 tries, else throws) before releasing. `dy` is the drop point from the top of `dst`, its middle by default.
 * @param {import('@playwright/test').Page} page
 * @param {string} src
 * @param {string} dst
 * @param {number} [dy]
 */
export async function drag(page, src, dst, dy) {
  const stable = async (sel) => {
    let prev = '';
    for (let i = 0; i < 20; i++) {
      const b = await page.locator(sel).boundingBox();
      if (JSON.stringify(b) === prev) return b;
      prev = JSON.stringify(b);
      await page.waitForTimeout(50);
    }
    throw new Error(`drag: ${sel} kept moving for 1 s`);
  };
  const over = (sel, x, y) => page.evaluate(([s, px, py]) => !!document.querySelector(s)?.contains(document.elementFromPoint(px, py)), [sel, x, y]);
  await page.waitForFunction(SETTLED);
  await page.locator(dst).scrollIntoViewIfNeeded();
  await page.waitForFunction(SETTLED);
  const a = await stable(src);
  const [ax, ay] = [a.x + a.width / 2, a.y + a.height / 2];
  if (!(await over(src, ax, ay))) throw new Error(`drag: the point (${ax}, ${ay}) is not over ${src}`);
  await page.mouse.move(ax, ay);
  await page.mouse.down();
  const b = await stable(dst);
  await page.mouse.move(b.x + 20, b.y + (dy ?? b.height / 2), { steps: 10 });
  for (let i = 0; ; i++) {
    const c = await stable(dst);
    const [x, y] = [c.x + 20, c.y + (dy ?? c.height / 2)];
    if (await over(dst, x, y)) break;
    if (i === 3) throw new Error(`drag: the point (${x}, ${y}) is not over ${dst}`);
    await page.mouse.move(x, y, { steps: 3 });
  }
  await page.mouse.up();
}

/**
 * Returns the AnyE2E test (a screenshot of the page on failure, CPU throttling and network replay) with AnyBoard fixtures: `home` (a seeded data folder, see `seedHome`), `base` (a server on it, stopped after the test), and `open(path)`, which opens `<base>/<path>`, waits until the view has rendered and its entry animations have finished, and returns the page. Console errors (except the 4xx responses the page handles) and requests outside the server fail the test.
 * @returns {import('@playwright/test').TestType<any, any>}
 */
function anyboardTest() {
  return base.extend({
    home: async ({}, use) => {
      await use(seedHome());
    },
    base: async ({ home }, use) => {
      const { url, proc } = await startServer(home.env);
      await use(url);
      proc.kill();
    },
    open: async ({ page, base }, use) => {
      const errors = [];
      const outside = [];
      page.on('console', (m) => { if (m.type() === 'error' && !HANDLED.test(m.text())) errors.push(m.text()); });
      page.on('pageerror', (e) => errors.push(String(e)));
      page.on('request', (r) => { if (!r.url().startsWith(base) && !r.url().startsWith('data:')) outside.push(r.url()); });
      await use(async (path) => {
        await page.goto(`${base}/${path}`);
        const hash = path.startsWith('#') ? path : '#/';
        await page.waitForSelector(`#view[data-route="${hash}"]`);
        await page.waitForFunction(SETTLED);
        return page;
      });
      expect(errors).toEqual([]);
      expect(outside).toEqual([]);
    },
  });
}

export const test = anyboardTest();
export { expect };

import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { chromium } from '@playwright/test';
import { ROOT, SETTLED, seedHome, startServer } from '../e2e/fixtures.mjs';

/**
 * Rebuilds docs/screenshots/board.png, card.png and home.png from the demo boards in docs/demo/: seeds a temporary data folder with the built binary (`DEVBOARD_BIN`, default target/debug), serves it and captures the page at 1440×900. Your own boards are never touched; backgrounds download from Pexels on first use, so without network the shots show gradients.
 * @returns {Promise<void>}
 */
async function main() {
  const { env } = seedHome();
  delete env.DEVBOARD_BACKGROUNDS_URL;
  const out = join(ROOT, 'docs', 'screenshots');
  mkdirSync(out, { recursive: true });
  const { url, proc } = await startServer(env);
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    for (const [name, hash] of [['board', '#/b/checkout'], ['card', '#/b/checkout/c/4'], ['home', '#/']]) {
      await page.goto(`${url}/${hash}`);
      await page.waitForSelector(`#view[data-route="${hash}"]`);
      await page.waitForFunction(SETTLED);
      await page.waitForTimeout(1500);
      await page.screenshot({ path: join(out, `${name}.png`) });
    }
  } finally {
    await browser.close();
    proc.kill();
  }
}

await main();

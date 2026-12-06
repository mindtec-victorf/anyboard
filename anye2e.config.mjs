import { defineConfig } from 'anye2e/config';

export default defineConfig({
  baseURL: 'http://127.0.0.1',
  specs: 'e2e/specs',
  playwrightConfig: 'e2e/playwright.config.mjs',
  impact: {
    sources: ['page/src', 'src/server', 'skills/devboard/web'],
    global: ['e2e/fixtures.mjs', 'e2e/playwright.config.mjs', 'package.json', 'skills/devboard/web/pkg/**'],
    unmapped: 'all',
  },
  status: { publish: 'off' },
});

import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: 'specs',
  fullyParallel: true,
  timeout: 30_000,
  expect: { timeout: 5_000 },
  use: { browserName: 'chromium' },
  projects: [
    { name: '1440-light', use: { viewport: { width: 1440, height: 1000 }, colorScheme: 'light', reducedMotion: 'no-preference' } },
    { name: '1920-dark-reduced', use: { viewport: { width: 1920, height: 1000 }, colorScheme: 'dark', reducedMotion: 'reduce' } },
  ],
});

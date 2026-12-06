import { test, expect, api } from '../fixtures.mjs';

test('the test server stays up for a test that runs longer than the 10 s it has to start', async ({ base }) => {
  await new Promise((r) => setTimeout(r, 11_000));
  expect((await api(base, '/api/boards'))[0]).toBe(200);
});

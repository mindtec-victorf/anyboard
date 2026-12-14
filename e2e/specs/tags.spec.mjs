import { test, expect, api } from '../fixtures.mjs';

test('the drawer adds a tag from the dropdown, recolors it from its palette, the card face shows the pill in that color, and × removes it', async ({ open, page, base }) => {
  await open('#/b/checkout/c/2');
  await page.waitForSelector('#drawer.on');
  await page.click('#drawer #add-tag');
  const input = page.locator('#drawer .tagbox input[name="tags"]');
  await expect(input).toBeFocused();
  await expect(page.locator('#tag-dd .tagrow')).toHaveText(['Critical']);
  await input.fill('ux');
  await page.locator('#tag-dd button.topt.new').click();
  await expect(page.locator('#drawer .chip.tg')).toHaveText(['ux×']);
  await expect.poll(async () => (await api(base, '/api/b/checkout/cards/2'))[1].tags).toEqual(['ux']);
  await expect(input).toBeFocused();

  await input.fill('');
  await input.press('Escape');
  await page.click('#drawer #add-tag');
  await page.locator('#tag-dd button.tsw[aria-label="Color of Critical"]').click();
  await expect(page.locator('#tag-dd .tagpal button.sw')).toHaveCount(7);
  await page.locator('#tag-dd .tagpal button.sw[aria-label="#7b61ff"]').click();
  await expect.poll(async () => (await api(base, '/api/b/checkout'))[1].board.tag_colors).toEqual({ Critical: '#7b61ff' });
  await expect(page.locator('.c[data-id="3"] .fv.lbl')).toHaveCSS('background-color', 'rgb(123, 97, 255)');
  await expect(page.locator('.c[data-id="3"] .fv.lbl')).toHaveCSS('color', 'rgb(0, 0, 0)');
  await expect(page.locator('#tag-dd button.topt[aria-selected="true"]')).toHaveText(['ux✓']);

  await page.locator('#tag-dd button.tsw[aria-label="Color of ux"]').click();
  await page.locator('#tag-dd .tagpal button.sw[aria-label="#d9534f"]').click();
  await expect(page.locator('.c[data-id="2"] .fv.lbl', { hasText: 'ux' })).toHaveCSS('background-color', 'rgb(217, 83, 79)');
  await expect(page.locator('#drawer .chip.tg')).toHaveCSS('background-color', 'rgb(217, 83, 79)');

  await page.locator('#drawer .chip.tg button.x').click();
  await expect.poll(async () => (await api(base, '/api/b/checkout/cards/2'))[1].tags ?? []).toEqual([]);
  await expect(page.locator('.c[data-id="2"] .fv.lbl')).toHaveCount(0);
});

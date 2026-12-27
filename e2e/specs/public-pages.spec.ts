import { containing, expect, see, test } from '../support';

test('shows the privacy policy to a guest', async ({ page }) => {
    await page.goto('/privacy');
    await expect(page).toHaveTitle(containing('Privacy Policy'));
    await see(page, 'Privacy Policy');
});

test('shows the terms of service to a guest', async ({ page }) => {
    await page.goto('/terms');
    await expect(page).toHaveTitle(containing('Terms of Service'));
    await see(page, 'Terms of Service');
});

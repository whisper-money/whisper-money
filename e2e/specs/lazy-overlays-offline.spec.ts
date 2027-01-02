import {
    auth,
    config,
    expect,
    loginAs,
    requestsSettled,
    test,
} from '../support';

/**
 * The menu's sheet and the integrations board load their code the first time
 * they open (lib/lazy-overlay.tsx). Without a connection it can only come from
 * what the service worker kept in advance.
 */

// What the page asks for and cannot reach is the point here.
test.use({
    failOnPageErrors: false,
    viewport: { width: 390, height: 844 },
});

test('opens the menu and the integrations board offline for the first time', async ({
    page,
}) => {
    await config({ 'subscriptions.enabled': false });
    await loginAs(page, await auth.user());
    await page.goto('/dashboard');
    await page.evaluate(() => navigator.serviceWorker.ready);
    await requestsSettled();
    await expect
        .poll(
            () =>
                page.evaluate(async () => {
                    const manifest = (await (
                        await fetch('/build/manifest.json')
                    ).json()) as Record<string, { file: string }>;
                    const parts = [
                        'user-menu/user-menu-sheet.tsx',
                        'integration-requests/integration-requests-drawer.tsx',
                    ].map(
                        (part) =>
                            manifest[`resources/js/components/${part}`].file,
                    );
                    const kept = await Promise.all(
                        parts.map((file) => caches.match(`/build/${file}`)),
                    );

                    return kept.every(Boolean);
                }),
            { timeout: 20_000 },
        )
        .toBe(true);

    await page.context().setOffline(true);
    await page.locator('[data-test=mobile-nav-more]').click();
    const menu = page.getByRole('dialog', { name: 'User menu' });
    await menu.getByRole('button', { name: 'Help & community' }).click();
    await menu.getByRole('button', { name: 'Request integration' }).click();

    // The drawer's own button, drawn by the board.
    await expect(
        page.getByRole('dialog').getByRole('button', {
            name: 'Request integration',
        }),
    ).toBeVisible();
});

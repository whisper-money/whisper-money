import {
    config,
    expect,
    loginAs,
    see,
    seedTransactionsPage,
    test,
    type TransactionsPage,
} from '../support';

let fixture: TransactionsPage;

/**
 * A row near the bottom of the window opens its menu above the pointer. The
 * menu must never slide in under the pointer: releasing the right button over
 * an item selects it, so the right click itself would run that action.
 */
test.beforeEach(async ({ page }) => {
    // Bypass the Stripe-backed subscription gate; gating itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    fixture = await seedTransactionsPage();
    await fixture.addOlderMovements(30);

    await loginAs(page, fixture.user);
});

test('keeps the row menu open when right-clicking a row at the bottom of the window', async ({
    page,
}) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');

    // Mark the lowest transaction row fully on screen (day headers have no
    // menu), so the click needs no scroll.
    const rowCenter = Number(
        await page.evaluate(`    (() => {
        const rows = [...document.querySelectorAll('tbody tr[data-slot="context-menu-trigger"]')]
            .filter((row) => row.getBoundingClientRect().bottom <= window.innerHeight);
        const row = rows[rows.length - 1];
        row.setAttribute('data-test', 'bottom-row');
        const rect = row.getBoundingClientRect();
        return rect.top + rect.height / 2;
    })()`),
    );

    expect(rowCenter).toBeGreaterThan(900 - 150);

    await page.locator('[data-test="bottom-row"]').click({ button: 'right' });
    await page.waitForTimeout(1000);
    await expect(page.locator('[role="menu"]')).toBeVisible();
    await see(page, 'Apply rules');
});

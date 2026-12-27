import {
    config,
    expect,
    loginAs,
    type Row,
    see,
    seedTransactionsPage,
    test,
    type TransactionsPage,
    updateWhere,
} from '../support';

let fixture: TransactionsPage;

/**
 * The one-at-a-time categorizer at /transactions/categorize: the queue of
 * movements with no category, the command palette that assigns one, and the
 * skip and previous controls that move through the queue.
 */
test.beforeEach(async ({ page }) => {
    // Bypass the Stripe-backed subscription gate; gating itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    fixture = await seedTransactionsPage();

    // Five movements with no category, newest first. Two share a merchant, the
    // shape the automation-rule suggestions are built around.
    const bakery = [
        await fixture.movement('Bakery visit Friday', -1850, '2026-05-22'),
        await fixture.movement('Bakery visit Tuesday', -2140, '2026-05-19'),
    ];
    await fixture.movement('Bookshop purchase', -3600, '2026-05-15');
    await fixture.movement('Pharmacy pickup', -1290, '2026-05-11');
    await fixture.movement('Hardware store tools', -5400, '2026-05-08');

    await updateWhere(
        'transactions',
        { id: bakery.map((row: Row) => row.id) },
        { creditor_name: 'Panaderia Central' },
    );

    await loginAs(page, fixture.user);
});

test('walks the uncategorized queue and assigns a category to each movement', async ({
    page,
}) => {
    await page.goto('/transactions/categorize');

    await see(page, 'Bakery visit Friday');
    await expect(
        page.locator('[data-testid="remaining-count"]').getByText('5'),
    ).toBeVisible();

    // The palette searches as you type, and picking a category brings up the
    // next movement.
    await page
        .locator('input[placeholder="Search categories..."]')
        .fill('Groc');
    await page.locator('[cmdk-item]:has-text("Groceries")').click();
    await see(page, 'Bakery visit Tuesday');
    await expect(
        page.locator('[data-testid="remaining-count"]').getByText('4'),
    ).toBeVisible();

    // Skipping leaves a movement uncategorized and moves on.
    await page.getByText('Skip', { exact: true }).first().click();
    await see(page, 'Bookshop purchase');
    await expect(
        page.locator('[data-testid="remaining-count"]').getByText('3'),
    ).toBeVisible();

    // There is no undo for an assignment on this screen; going back is how a
    // skipped movement is picked up again.
    await page.getByText('Prev', { exact: true }).first().click();
    await see(page, 'Bakery visit Tuesday');
    await expect(
        page.locator('[data-testid="remaining-count"]').getByText('4'),
    ).toBeVisible();

    await page.locator('[cmdk-item]:has-text("Transport")').click();
    await see(page, 'Bookshop purchase');

    await page.locator('[cmdk-item]:has-text("Groceries")').click();
    await see(page, 'Pharmacy pickup');

    await page.locator('[cmdk-item]:has-text("Groceries")').click();
    await see(page, 'Hardware store tools');

    await page.locator('[cmdk-item]:has-text("Groceries")').click();
    await see(page, 'All Done!');
    await see(page, "You've categorized all your transactions.");

    // Every assignment landed on the movement that was on screen at the time.
    expect(
        (await fixture.movementNamed('Bakery visit Friday')).category_id,
    ).toBe(fixture.groceries.id);
    expect(
        (await fixture.movementNamed('Bakery visit Tuesday')).category_id,
    ).toBe(fixture.transport.id);
    expect((await fixture.movementNamed('Bookshop purchase')).category_id).toBe(
        fixture.groceries.id,
    );
    expect((await fixture.movementNamed('Pharmacy pickup')).category_id).toBe(
        fixture.groceries.id,
    );
    expect(
        (await fixture.movementNamed('Hardware store tools')).category_id,
    ).toBe(fixture.groceries.id);
});

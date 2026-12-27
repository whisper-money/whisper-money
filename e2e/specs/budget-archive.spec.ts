import {
    config,
    createBudget,
    createCategory,
    dontSee,
    expect,
    forCategories,
    fresh,
    loginAs,
    planning,
    see,
    test,
} from '../support';

/**
 * Archiving a budget and the per-budget notification switches, the two parts of
 * a budget's life that budget-crud.spec.ts does not touch.
 *
 * What archiving does to the periods is asserted in rust/tests;
 * here it is about the screen: the dialog explains itself, the budget turns
 * read-only and drops out of the live Planning list.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });
});

test('archives a budget from its page and folds it into the archived section', async ({
    page,
}) => {
    const user = await planning.user();
    const category = await createCategory({
        user_id: user.id,
        name: 'Groceries',
    });
    const budget = await createBudget(
        { user_id: user.id, name: 'Household budget' },
        'monthly',
        forCategories(category),
    );

    await loginAs(page, user);

    await page.goto(`/budgets/${budget.id}`);

    await see(page, 'Household budget');
    await page.locator('[aria-label="More options"]').click();
    await page.locator('[role="menuitem"]:has-text("Archive budget")').click();
    await see(page, 'Archive budget');
    await see(
        page,
        'It stops counting from today. New transactions will never land in it again, not even ones dated before today.',
    );
    await page
        .locator('[role="alertdialog"] button:has-text("Archive budget")')
        .click();
    await see(page, 'Archived');

    expect((await fresh(budget)).archived_at).not.toBeNull();

    // Read-only from here: only deleting it outright is still on offer.
    await page.locator('[aria-label="More options"]').click();
    await see(page, 'Delete budget');
    await dontSee(page, 'Edit budget');
    await dontSee(page, 'Archive budget');

    await page.goto('/budgets');
    await see(page, 'Budgets');
    await dontSee(page, 'Household budget');
    await page.locator('button:has-text("Archived (1)")').click();
    await see(page, 'Household budget');
});

test('keeps a budget notification preference after a reload', async ({
    page,
}) => {
    const user = await planning.user();
    const budget = await createBudget({
        user_id: user.id,
        name: 'Household budget',
        notify_on_over_limit: false,
    });

    const overLimitToggle = '[aria-label="Household budget – Over limit"]';

    await loginAs(page, user);

    await page.goto('/settings/notifications');

    await see(page, 'Email notifications');
    await see(page, 'Household budget');
    await expect(page.locator(overLimitToggle)).toHaveAttribute(
        'data-state',
        'unchecked',
    );
    await page.locator(overLimitToggle).click();
    await expect(page.locator(overLimitToggle)).toHaveAttribute(
        'data-state',
        'checked',
    );
    // The checkbox is uncontrolled, so it flips locally and nothing else on
    // screen moves when the request comes back. Waiting for the network to
    // go quiet is what keeps the reload below from racing the PATCH.
    await page.waitForLoadState('networkidle');

    // A full reload is what proves it persisted: the state now comes from the
    // server rather than from the click.
    await page.goto('/settings/notifications');
    await expect(page.locator(overLimitToggle)).toHaveAttribute(
        'data-state',
        'checked',
    );

    expect((await fresh(budget)).notify_on_over_limit).toBe(1);
});

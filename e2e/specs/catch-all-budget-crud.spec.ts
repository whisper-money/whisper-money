import {
    createBudget,
    createBudgetPeriod,
    createCategory,
    createUser,
    dontSee,
    expect,
    expectPath,
    loginAs,
    now,
    row,
    screenshot,
    see,
    test,
} from '../support';

test('catch-all toggle hides category and label selection', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: now() });

    await createCategory({ user_id: user.id, name: 'Groceries' });

    await loginAs(page, user);

    await page.goto('/budgets');

    await see(page, 'Budgets');
    await see(page, 'Create');
    await page.getByText('Create', { exact: true }).first().click();
    await page.locator('[role="menuitem"]:has-text("Budget")').click();
    await see(page, 'Create Budget');
    await see(page, 'Catch-all budget');
    await see(page, 'Categories');
    await screenshot(page, 'catch-all-create-default');
    await page.locator('#name').fill('Everything Else');
    await page.locator('#allocated-amount').fill('500');
    await page.locator('label:has-text("Budget Name")').click();
    await page.locator('label:has-text("Catch-all budget")').click();
    await page.waitForTimeout(1000);
    await dontSee(page, 'Select categories');
    await dontSee(page, 'Select labels');
    await screenshot(page, 'catch-all-create-enabled');
    await expect(
        page.locator('[role="dialog"] button[type="submit"]'),
    ).toBeEnabled();
});

test('user can create a catch-all budget', async ({ page }) => {
    const user = await createUser({ onboarded_at: now() });

    await loginAs(page, user);

    await page.goto('/budgets');

    await see(page, 'Create');
    await page.getByText('Create', { exact: true }).first().click();
    await page.locator('[role="menuitem"]:has-text("Budget")').click();
    await page.locator('#name').fill('Everything Else');
    await page.locator('label:has-text("Catch-all budget")').click();
    await page.locator('#allocated-amount').fill('500');
    await page.locator('label:has-text("Budget Name")').click();
    await page.locator('[role="dialog"] button[type="submit"]').click();
    await expectPath(page, /^\/budgets\//);
    await see(page, 'Everything Else');

    const budget = await row('budgets', {
        user_id: user.id,
        name: 'Everything Else',
    });
    expect(budget).not.toBeNull();
    expect(budget.is_catch_all).toBe(1);
});

test('catch-all budget is labelled in the budget list', async ({ page }) => {
    const user = await createUser({ onboarded_at: now() });

    const budget = await createBudget(
        { user_id: user.id, name: 'Everything Else' },
        'catchAll',
        'monthly',
    );

    await createBudgetPeriod({
        budget_id: budget.id,
        start_date: now().startOfMonth(),
        end_date: now().endOfMonth(),
        allocated_amount: 50000,
    });

    await loginAs(page, user);

    await page.goto('/budgets');

    await see(page, 'Everything Else');
    await see(page, 'All untracked expenses');
    await screenshot(page, 'catch-all-budget-list-card');
});

test('edit dialog shows the catch-all budget as read-only tracking', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: now() });

    const budget = await createBudget(
        { user_id: user.id, name: 'Everything Else' },
        'catchAll',
        'monthly',
    );

    await createBudgetPeriod({
        budget_id: budget.id,
        start_date: now().startOfMonth(),
        end_date: now().endOfMonth(),
        allocated_amount: 50000,
    });

    await loginAs(page, user);

    await page.goto(`/budgets/${budget.id}`);

    await see(page, 'Everything Else');
    await page.locator('[aria-label="More options"]').click();
    await page.getByText('Edit budget', { exact: true }).first().click();
    await see(page, 'Edit Budget');
    await see(page, 'All untracked expenses');
    await see(
        page,
        'This catch-all budget tracks every expense that no other budget covers.',
    );
    await screenshot(page, 'catch-all-edit-dialog');
});

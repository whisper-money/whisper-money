import {
    containing,
    count,
    createBudget,
    createCategory,
    createUser,
    dontSee,
    expect,
    expectPath,
    expectScript,
    forCategories,
    fresh,
    loginAs,
    now,
    row,
    see,
    test,
} from '../support';

test('user can create a budget with category', async ({ page }) => {
    const user = await createUser({ onboarded_at: now() });

    const category = await createCategory({
        user_id: user.id,
        name: 'Groceries',
    });

    await loginAs(page, user);

    await page.goto('/budgets');

    await see(page, 'Budgets');
    await see(page, 'Create');
    await page.getByText('Create', { exact: true }).first().click();
    await page.locator('[role="menuitem"]:has-text("Budget")').click();
    await see(page, 'Create Budget');
    await page.locator('#name').fill('Monthly Groceries');
    await page.locator('#period-type').click();
    await page.locator('[role="option"]:has-text("Monthly")').click();
    await page.locator('button:has-text("Select categories")').click();
    await page.locator(`[role="option"]:has-text("${category.name}")`).click();
    await page.locator('#categories').click();
    // Close the categories combobox popover
    await page.waitForTimeout(500);
    await page.locator('button:has-text("Carry Over")').click();
    await page.locator('[role="option"]:has-text("Reset/Pool")').click();
    await page.locator('#allocated-amount').fill('500');
    await page.locator('label:has-text("Rollover Type")').click();
    // Click elsewhere to blur the amount input
    await page.waitForTimeout(1000);
    await page.locator('[role="dialog"] button[type="submit"]').click();
    await expectPath(page, /^\/budgets\//);
    await see(page, 'Monthly Groceries');
    await see(page, 'Budget Spending');

    const budget = await row('budgets', {
        user_id: user.id,
        name: 'Monthly Groceries',
    });
    expect(budget).not.toBeNull();
    expect(
        await count('budget_category', {
            budget_id: budget.id,
            category_id: category.id,
        }),
    ).toBe(1);
});

test('user can update budget name', async ({ page }) => {
    const user = await createUser({ onboarded_at: now() });

    const category = await createCategory({ user_id: user.id });
    const budget = await createBudget(
        { user_id: user.id, name: 'Old Name' },
        forCategories(category),
    );

    await loginAs(page, user);

    await page.goto(`/budgets/${budget.id}`);

    await see(page, 'Old Name');
    await page.locator('[aria-label="More options"]').click();
    await page.getByText('Edit budget', { exact: true }).first().click();
    await page.waitForTimeout(1000);
    await see(page, 'Edit Budget');
    await page.locator('#name').fill('New Budget Name');
    await page.locator('#allocated-amount').fill('500');
    await page.locator('button:has-text("Save Changes")').click();
    await expect(page).toHaveTitle(containing('New Budget Name'));
    await page.waitForLoadState('networkidle');
    await expectScript(
        page,
        'document.querySelector(\'[role="dialog"]\') === null',
    );
    await expectPath(page, `/budgets/${budget.id}`);
    await see(page, 'Budget Spending');
    await see(page, 'New Budget Name');
    await expect(page).toHaveTitle(containing('New Budget Name'));

    expect(
        await count('budgets', { id: budget.id, name: 'New Budget Name' }),
    ).toBeGreaterThan(0);
});

test('user can delete a budget', async ({ page }) => {
    const user = await createUser({ onboarded_at: now() });

    const category = await createCategory({ user_id: user.id });
    const budget = await createBudget(
        { user_id: user.id, name: 'Budget to Delete' },
        forCategories(category),
    );

    await loginAs(page, user);

    await page.goto(`/budgets/${budget.id}`);

    await see(page, 'Budget to Delete');
    await page.locator('[aria-label="More options"]').click();
    await page.getByText('Delete budget', { exact: true }).first().click();
    await see(page, 'Delete Budget');
    await see(page, 'Are you sure');
    await page.locator('button:has-text("Delete")').click();
    await expectPath(page, '/budgets');
    await see(page, 'Budgets');
    await page.waitForTimeout(1000);
    await dontSee(page, 'Budget to Delete');

    expect((await fresh(budget)).deleted_at).not.toBeNull();
});

test('budget creation validates required fields', async ({ page }) => {
    const user = await createUser({ onboarded_at: now() });

    await loginAs(page, user);

    await page.goto('/budgets');

    await see(page, 'Budgets');
    await see(page, 'Create');
    await page.getByText('Create', { exact: true }).first().click();
    await page.locator('[role="menuitem"]:has-text("Budget")').click();
    await see(page, 'Create Budget');
    await expect(
        page.locator('button[type="submit"]:has-text("Create Budget")'),
    ).toHaveAttribute('disabled', '');
});

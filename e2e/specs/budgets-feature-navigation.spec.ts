import {
    createBudget,
    createCategory,
    createUser,
    expectPath,
    forCategories,
    loginAs,
    now,
    see,
    test,
} from '../support';

test('user can view a specific budget', async ({ page }) => {
    const user = await createUser({ onboarded_at: now() });

    const category = await createCategory({ user_id: user.id });
    const budget = await createBudget(
        { user_id: user.id, name: 'My Monthly Budget' },
        forCategories(category),
    );

    await loginAs(page, user);

    await page.goto('/budgets');

    await see(page, 'My Monthly Budget');
    await page.getByText('View Details', { exact: true }).first().click();
    await expectPath(page, `/budgets/${budget.id}`);
    await see(page, 'My Monthly Budget');
});

import {
    config,
    createAccount,
    createBudget,
    createBudgetPeriod,
    createCategory,
    createTransaction,
    createUser,
    dontSee,
    expect,
    fakeCurrencyApi,
    forCategories,
    fresh,
    insert,
    loginAs,
    now,
    see,
    test,
    uuid,
} from '../support';

/**
 * "My share" end to end: one expense set to 25 % from the transactions table
 * moves every figure that counts it, the dashboard's monthly spending, the
 * cashflow expenses and the budget's spent amount, to a quarter of what they
 * read before.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });

    await fakeCurrencyApi();
});

test('counts a quarter of an expense everywhere once its share is set to 25 %', async ({
    page,
}) => {
    const user = await createUser({ currency_code: 'USD' }, 'onboarded');

    const account = await createAccount({
        user_id: user.id,
        name: 'Main Checking',
        type: 'checking',
        currency_code: 'USD',
    });
    const groceries = await createCategory({
        user_id: user.id,
        name: 'Groceries',
        type: 'expense',
    });
    const budget = await createBudget(
        { user_id: user.id, name: 'Food' },
        forCategories(groceries),
    );
    const period = await createBudgetPeriod({
        budget_id: budget.id,
        start_date: now().startOfMonth(),
        end_date: now().endOfMonth(),
        allocated_amount: 500000,
    });
    // Today, so it lands in the month every page reads; $1,960 is $490 at 25 %.
    const expense = await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: groceries.id,
        description: 'Weekly shop',
        amount: -196000,
        currency_code: 'USD',
        transaction_date: now().toDateString(),
    });
    await insert('budget_transactions', [
        {
            id: uuid(),
            transaction_id: expense.id,
            budget_period_id: period.id,
            amount: 196000,
            created_at: now(),
            updated_at: now(),
        },
    ]);

    await loginAs(page, user);

    const cashflow = `/cashflow?period=${now().toMonthString()}`;

    await page.goto('/dashboard');
    await see(page, 'so the rows add up to $1,960');
    await page.goto(cashflow);
    await see(page, 'Net Cashflow');
    await see(page, '$1,960');
    await page.goto('/budgets');
    await see(page, 'Food');
    await see(page, '$1,960');

    await page.goto('/transactions');
    await see(page, 'Weekly shop');
    await page.locator('tbody button:has-text("Open menu")').click();
    await page.locator('[role="menuitem"]:has-text("My share…")').click();
    await see(page, 'My share of this transaction');
    await page
        .locator('[role="dialog"] button[aria-pressed]:has-text("25%")')
        .click();
    await page.locator('[role="dialog"] button:has-text("Save")').click();
    await dontSee(page, 'My share of this transaction');

    await expect
        .poll(async () => (await fresh(expense)).ownership_percentage)

        .toBe('25.00');

    await page.goto('/dashboard');
    await see(page, 'so the rows add up to $490');
    await dontSee(page, '$1,960');
    await page.goto(cashflow);
    await see(page, 'Net Cashflow');
    await see(page, '$490');
    await dontSee(page, '$1,960');
    await page.goto('/budgets');
    await see(page, 'Food');
    await see(page, '$490');
    await dontSee(page, '$1,960');
    // The row itself shows the user's share, as the budget's totals count it.
    await page.goto(`/budgets/${budget.id}`);
    await see(page, 'Weekly shop');
    await see(page, '$490');
});

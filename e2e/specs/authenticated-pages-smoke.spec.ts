import {
    attachLabel,
    config,
    createAccount,
    createAccountBalance,
    createAchievement,
    createAutomationRule,
    createBank,
    createBankingConnection,
    createBudget,
    createBudgetPeriod,
    createCategory,
    createLabel,
    createMonthlySummary,
    createSavingsGoal,
    createTransaction,
    createUser,
    fakeCardBrowser,
    fakeCurrencyApi,
    forCategories,
    forgetStoredCards,
    loginAs,
    now,
    row,
    type Row,
    see,
    test,
} from '../support';

/**
 * Every screen a signed-in reader can reach, opened with data behind it.
 *
 * A page that throws on render answers 200 all the same, so the HTTP tests next
 * door cannot see it. This walks the list, asserts on something only that page
 * prints, and fails on the first JavaScript error. The phone-width run is here
 * because several of the regressions it would have caught were mobile-only.
 *
 * `/settings/banks` is not in the list: it answers JSON, not a page.
 */
test.beforeEach(async () => {
    // The suite turns the paywall off for every test (support/test.ts), and
    // with it off both `/settings/billing` and `/subscribe` bounce to the
    // dashboard. They are on the list, so it goes back on and the reader below
    // pays for a plan.
    await config({ 'subscriptions.enabled': true });

    // The share card the summary screens ask for is drawn by a headless browser
    // in production; any picture is all these assertions need.
    await fakeCardBrowser();

    await fakeCurrencyApi();
});

test.afterEach(async () => {
    await forgetStoredCards();
});

/**
 * One reader with a little of everything, so no screen lands on its empty state.
 *
 * Subscribed, because the paywall is on for these tests: everything behind it
 * has to open, and `/settings/billing` only shows the plan to someone who has
 * one.
 */
async function seedSmokeReader(): Promise<Row> {
    const user = await createUser(
        { currency_code: 'USD', locale: 'en' },
        'onboarded',
        'subscribed',
    );

    const bank = await createBank({ name: 'Smoke Bank' });

    const account = await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Smoke Checking',
        type: 'checking',
        currency_code: 'USD',
    });

    await createAccountBalance({
        account_id: account.id,
        balance_date: now().subMonths(2).toDateString(),
        balance: 180000,
    });
    await createAccountBalance({
        account_id: account.id,
        balance_date: now().toDateString(),
        balance: 250000,
    });

    const groceries = await createCategory({
        user_id: user.id,
        name: 'Smoke Groceries',
        type: 'expense',
    });
    const salary = await createCategory({
        user_id: user.id,
        name: 'Smoke Salary',
        type: 'income',
    });

    const label = await createLabel({ user_id: user.id, name: 'Smoke Label' });

    for (const [description, amount, categoryId] of [
        ['Smoke weekly shop', -4210, groceries.id],
        ['Smoke payday', 300000, salary.id],
    ]) {
        const transaction = await createTransaction({
            user_id: user.id,
            account_id: account.id,
            category_id: categoryId,
            description: description,
            amount: amount,
            currency_code: 'USD',
            transaction_date: now().toDateString(),
        });

        await attachLabel(transaction, label);
    }

    // The one row the categorize screen exists for.
    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: null,
        description: 'Smoke uncategorized coffee',
        amount: -420,
        currency_code: 'USD',
        transaction_date: now().toDateString(),
    });

    const budget = await createBudget(
        { user_id: user.id, name: 'Smoke Budget', period_start_day: 1 },
        'monthly',
        forCategories(groceries),
    );
    await createBudgetPeriod({
        budget_id: budget.id,
        start_date: now().startOfMonth(),
        end_date: now().endOfMonth(),
    });

    await createSavingsGoal({
        user_id: user.id,
        name: 'Smoke Goal',
        target_amount: 500000,
    });

    await createMonthlySummary(
        {
            user_id: user.id,
            space_id: user.current_space_id,
            period: now().subMonth().toMonthString(),
        },
        'sent',
    );

    await createAchievement({
        key: 'net_worth.2',
        user_id: user.id,
        space_id: user.current_space_id,
        currency_code: 'USD',
    });

    await createBankingConnection({
        user_id: user.id,
        aspsp_name: 'Smoke Connected Bank',
    });

    await createAutomationRule({
        user_id: user.id,
        title: 'Smoke Rule',
        action_category_id: groceries.id,
    });

    return user;
}

/**
 * Fill the model ids into a path from the dataset.
 */
async function smokePagePath(path: string, user: Row): Promise<string> {
    const ids: Record<string, string> = {
        '{account}': (await row('accounts', { user_id: user.id })).id,
        '{budget}': (await row('budgets', { user_id: user.id })).id,
        '{savingsGoal}': (await row('savings_goals', { user_id: user.id })).id,
        '{summary}': (await row('monthly_summaries', { user_id: user.id })).id,
    };

    return path.replace(/\{\w+\}/, (name) => ids[name]);
}

const PAGES = {
    dashboard: ['/dashboard', 'Overview of your financial health'],
    transactions: ['/transactions', 'Smoke weekly shop'],
    categorize: ['/transactions/categorize', 'Smoke uncategorized coffee'],
    accounts: ['/accounts', 'View and manage your bank accounts'],
    account: ['/accounts/{account}', 'Smoke Checking'],
    budgets: ['/budgets', 'Budgets'],
    budget: ['/budgets/{budget}', 'Smoke Budget'],
    'savings goal': ['/savings-goals/{savingsGoal}', 'Smoke Goal'],
    cashflow: ['/cashflow', 'Track your income, expenses, and savings'],
    summaries: ['/summaries', 'Monthly summaries'],
    summary: ['/summaries/{summary}', 'The figures'],
    progress: ['/progress', 'Every milestone your money has crossed'],
    notifications: [
        '/notifications',
        'Everything that happened in your account',
    ],
    'profile settings': ['/settings/profile', 'Profile information'],
    'account settings': ['/settings/account', 'Profile information'],
    'appearance settings': ['/settings/appearance', 'Appearance settings'],
    'automation rule settings': [
        '/settings/automation-rules',
        'Categories, labels & rules',
    ],
    'billing settings': ['/settings/billing', 'Your Standard plan'],
    'category settings': ['/settings/categories', 'Categories, labels & rules'],
    connections: [
        '/settings/connections',
        'Manage your connected bank accounts',
    ],
    'label settings': ['/settings/labels', 'Categories, labels & rules'],
    'mcp settings': ['/settings/mcp', 'AI Connector'],
    'notification settings': ['/settings/notifications', 'Email notifications'],
    'password settings': ['/settings/password', 'Update password'],
    'delete account settings': ['/settings/delete-account', 'Delete account'],
};

for (const [name, [path, expected]] of Object.entries(PAGES)) {
    test(`opens every authenticated page (${name})`, async ({ page }) => {
        const user = await seedSmokeReader();

        await loginAs(page, user);

        await page.goto(await smokePagePath(path, user));
        await see(page, expected);
    });
}

for (const [name, [path, expected]] of Object.entries(PAGES)) {
    test(`opens every authenticated page at phone width (${name})`, async ({
        page,
    }) => {
        const user = await seedSmokeReader();

        await loginAs(page, user);

        await page.setViewportSize({ width: 390, height: 844 });
        await page.goto(await smokePagePath(path, user));
        await see(page, expected);
    });
}

test('opens the paywall for a reader without a plan', async ({ page }) => {
    // Its own test: the paywall is the one screen a subscriber never sees, so it
    // cannot ride the list above.
    const user = await createUser(
        { currency_code: 'USD', locale: 'en' },
        'onboarded',
    );

    await loginAs(page, user);

    await page.goto('/subscribe');
    await see(page, 'Try Standard free for 14 days');
});

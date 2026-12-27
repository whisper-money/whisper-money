import {
    config,
    createAccount,
    createAccountBalance,
    createBank,
    createCategory,
    createTransaction,
    createUser,
    dontSee,
    expect,
    fakeCurrencyApi,
    fresh,
    loginAs,
    Moment,
    now,
    type Row,
    see,
    test,
} from '../support';

/**
 * The dashboard with a reader's data on it.
 *
 * The page went down twice in production through a render loop in the net worth
 * chart (PHP-LARAVEL-3B, and PHP-LARAVEL-47 on a phone), and twice more it
 * printed the wrong figure (WM-5D8C, WM-60CF). None of that shows up in a test
 * that only asserts the page title, so these drive the real chart with real
 * balances and move the pointer across it.
 */
test.beforeEach(async () => {
    // The paywall is not what these assertions are about.
    await config({ 'subscriptions.enabled': false });

    // Everything is seeded in the reader's own currency, so no rate is ever
    // fetched. The stub is the guard for that, not a fixture.
    await fakeCurrencyApi();
});

/**
 * One reader with three accounts of different types, a fourth that was archived,
 * a quarter of balances behind them and three months of spending.
 *
 * Every figure is pinned. The dashboard prints, for this seed:
 * - net worth $12,500.00 — checking $2,500.00 plus savings $10,000.00. The loan
 *   is out because loans default off (#1012), and the archived account is worth
 *   nothing from the day it was archived (WM-60CF).
 * - this month: income $3,000, expenses $1,890, net $1,110 — the archived
 *   account's $500 of fees counts towards none of it.
 * - spending this month: Rent, $1,200 the top category, adding up to the
 *   same $1,890 as the cashflow card.
 */
async function seedDashboardReader(user: Row) {
    const bank = await createBank({ name: 'Dashboard Bank' });

    const accounts: Record<string, [string, string, Moment | null, number[]]> =
        {
            checking: [
                'Everyday Checking',
                'checking',
                null,
                [150000, 200000, 220000, 240000, 250000],
            ],
            savings: [
                'Rainy Day Savings',
                'savings',
                null,
                [800000, 850000, 900000, 950000, 1000000],
            ],
            loan: [
                'Car Loan',
                'loan',
                null,
                [650000, 600000, 570000, 540000, 500000],
            ],
            archived: [
                'Closed Account',
                'checking',
                now().subMonths(2),
                [300000, 300000, 300000, 300000, 300000],
            ],
        };

    const created: Record<string, Row> = {};

    for (const [key, [name, type, archivedAt, balances]] of Object.entries(
        accounts,
    )) {
        const account = await createAccount({
            user_id: user.id,
            bank_id: bank.id,
            name: name,
            type: type,
            currency_code: 'USD',
            archived_at: archivedAt,
        });

        // The oldest one sits before the chart's 12-month window, so every month
        // it draws carries a figure and the tooltip has something to say
        // wherever the pointer lands.
        for (const [index, daysAgo] of [400, 90, 60, 30, 0].entries()) {
            await createAccountBalance({
                account_id: account.id,
                balance_date: now().subDays(daysAgo).toDateString(),
                balance: balances[index],
            });
        }

        created[key] = account;
    }

    const categories: Record<string, Row> = {};

    for (const [name, type] of Object.entries({
        Rent: 'expense',
        Groceries: 'expense',
        'Dining Out': 'expense',
        Transport: 'expense',
        Salary: 'income',
        'Savings Pot': 'savings',
        'Closed Account Fees': 'expense',
    })) {
        categories[name] = await createCategory({
            user_id: user.id,
            name: name,
            type: type,
        });
    }

    // Today, so every row lands in this month, the period the cashflow and
    // spending cards read, whichever day of the month the suite runs on.
    for (const [category, amount] of Object.entries({
        Rent: -120000,
        Groceries: -42000,
        'Dining Out': -18000,
        Transport: -9000,
        Salary: 300000,
        'Savings Pot': -50000,
    })) {
        await createTransaction({
            user_id: user.id,
            account_id: created.checking.id,
            category_id: categories[category].id,
            amount: amount,
            currency_code: 'USD',
            transaction_date: now().toDateString(),
        });
    }

    // Spending on the archived account, dated after the day it was archived. It
    // counts towards nothing — not this month's expenses, not the top
    // categories — which is the half of WM-60CF that balances do not cover.
    await createTransaction({
        user_id: user.id,
        account_id: created.archived.id,
        category_id: categories['Closed Account Fees'].id,
        amount: -50000,
        currency_code: 'USD',
        transaction_date: now().toDateString(),
    });

    // The two months before, small enough that they cannot outgrow Rent even on
    // the one day of the month where the 30-day window reaches back into them.
    for (const monthsAgo of [1, 2]) {
        for (const [category, amount] of Object.entries({
            Groceries: -30000,
            'Dining Out': -12000,
            Salary: 300000,
        })) {
            await createTransaction({
                user_id: user.id,
                account_id: created.checking.id,
                category_id: categories[category].id,
                amount: amount,
                currency_code: 'USD',
                transaction_date: now()
                    .subMonths(monthsAgo)
                    .startOfMonth()
                    .toDateString(),
            });
        }
    }

    return created;
}

test('shows the seeded balances, spending and cashflow', async ({ page }) => {
    const user = await createUser({ currency_code: 'USD' }, 'onboarded');
    await seedDashboardReader(user);

    await loginAs(page, user);

    await page.goto('/dashboard');

    await see(page, 'Overview of your financial health');
    // Net worth: the two assets, with the loan off by default and the
    // archived account worth nothing since the day it was archived.
    await see(page, 'Net Worth Evolution');
    await see(page, '$12,500.00');
    // One card per live account, the loan included and counted as a debt.
    await see(page, 'Everyday Checking');
    await see(page, '$2,500.00');
    await see(page, 'Rainy Day Savings');
    await see(page, '$10,000.00');
    await see(page, 'Car Loan');
    await see(page, '-$5,000.00');
    // The archived account keeps its history in the chart but is off the page.
    await dontSee(page, 'Closed Account');
    // This month's spending, with nothing the archived account spent
    // among it, adding up to the cashflow expense.
    await see(page, 'Spending this month');
    await see(page, 'so the rows add up to $1,890');
    await see(page, 'Rent');
    await see(page, '$1,200');
    await dontSee(page, 'Closed Account Fees');
    // This month's cashflow.
    await see(page, "This month's income and expenses");
    await see(page, '$3,000');
    await see(page, '$1,890');
    await see(page, '$1,110');
});

test('draws the net worth chart and stays quiet while the pointer crosses it', async ({
    page,
}) => {
    const user = await createUser({ currency_code: 'USD' }, 'onboarded');
    await seedDashboardReader(user);

    await loginAs(page, user);

    await page.goto('/dashboard');

    await see(page, 'Net Worth Evolution');
    await expect(
        page.locator('[data-testid="net-worth-chart"] .recharts-surface'),
    ).toBeAttached();
    // The regression behind both outages: a pointer over the chart put
    // recharts and the tooltip into a render loop and took the page down. So
    // the pointer goes onto the chart, off it, and back on.
    await page
        .locator('[data-testid="net-worth-chart"] .recharts-surface')
        .hover();
    // The tooltip's own total line, which nothing else on the page prints.
    await see(page, 'Total');
    await see(page, '$12,500.00');
    await page.locator('h2:has-text("Accounts")').hover();
    await page
        .locator('[data-testid="net-worth-chart"] .recharts-surface')
        .hover();
    await see(page, 'Total');
});

test('draws the net worth chart on a phone-sized screen', async ({ page }) => {
    const user = await createUser({ currency_code: 'USD' }, 'onboarded');
    await seedDashboardReader(user);

    await loginAs(page, user);

    // The second outage was only ever reproduced on a phone.
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/dashboard');

    await see(page, 'Net Worth Evolution');
    await see(page, '$12,500.00');
    await expect(
        page.locator('[data-testid="net-worth-chart"] .recharts-surface'),
    ).toBeAttached();
    await page
        .locator('[data-testid="net-worth-chart"] .recharts-surface')
        .hover();
    await see(page, 'Total');
    await see(page, 'Everyday Checking');
});

test('hides an account from the dashboard and brings it back', async ({
    page,
}) => {
    // Onboarded past the 14 days of the "Finish setting up" card: the card
    // pushes the net worth chart under the spot where the dialog's toggle was,
    // and the chart's tooltip there lists every account by name.
    const user = await createUser(
        { currency_code: 'USD', onboarded_at: now().subDays(15) },
        'onboarded',
    );
    const accounts = await seedDashboardReader(user);
    const savings = accounts.savings;

    await loginAs(page, user);

    await page.goto('/dashboard');

    await see(page, 'Rainy Day Savings');
    await page.locator('[aria-label="Edit accounts"]').click();
    await see(page, 'Toggle visibility and drag to reorder.');
    await page
        .locator(
            `[data-testid="account-visibility-toggle"][data-account-id="${savings.id}"]`,
        )
        .click();
    await expect(
        page.locator(
            `[data-testid="account-visibility-toggle"][data-account-id="${savings.id}"][aria-pressed="false"]`,
        ),
    ).toBeAttached();
    await page.locator('[data-slot="dialog-content"]').press('Escape');
    await dontSee(page, 'Rainy Day Savings');
    await see(page, 'Everyday Checking');

    // The choice is the reader's, so it is kept rather than redrawn each visit.
    await expect
        .poll(async () => (await fresh(savings)).hidden_on_dashboard)
        .toBe(1);

    await page.locator('[aria-label="Edit accounts"]').click();
    await see(page, 'Toggle visibility and drag to reorder.');
    await page
        .locator(
            `[data-testid="account-visibility-toggle"][data-account-id="${savings.id}"]`,
        )
        .click();
    await page.locator('[data-slot="dialog-content"]').press('Escape');
    await see(page, 'Rainy Day Savings');

    await expect
        .poll(async () => (await fresh(savings)).hidden_on_dashboard)
        .toBe(0);
});

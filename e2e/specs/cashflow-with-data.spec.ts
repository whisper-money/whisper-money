import {
    config,
    createAccount,
    createBank,
    createCategory,
    createTransaction,
    createUser,
    dontSee,
    expect,
    fakeCurrencyApi,
    loginAs,
    now,
    type Row,
    see,
    test,
} from '../support';

/**
 * The cashflow screen with two months of money behind it.
 *
 * Every figure the screen prints is worked out in the browser from four
 * endpoints, so the only place the whole chain is proven is here: the cards, the
 * period the reader is looking at, the breakdown a refund has to net into
 * (#987), and the sankey that draws it all.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });

    await fakeCurrencyApi();
});

/**
 * One reader, two consecutive months, everything in their own currency.
 *
 * This month: salary $4,000 in, rent $1,500 and groceries $600 out, $180 of it
 * refunded, and $700 moved to savings. So income $4,000, expenses $1,920, net
 * $2,080, groceries $420 once the refund nets against it.
 *
 * Last month: salary $3,500 in and rent $1,200 out, so net $2,300.
 */
async function seedCashflowReader(user: Row): Promise<void> {
    const bank = await createBank({ name: 'Cashflow Bank' });

    const checking = await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Main Checking',
        type: 'checking',
        currency_code: 'USD',
    });

    const categories: Record<string, Row> = {};

    for (const [name, type] of Object.entries({
        Salary: 'income',
        Rent: 'expense',
        Groceries: 'expense',
        'To Savings': 'savings',
    })) {
        categories[name] = await createCategory({
            user_id: user.id,
            name: name,
            type: type,
        });
    }

    const book = async (category: string, amount: number, date: string) => {
        await createTransaction({
            user_id: user.id,
            account_id: checking.id,
            category_id: categories[category].id,
            amount: amount,
            currency_code: 'USD',
            transaction_date: date,
        });
    };

    // Today's date, so the rows land in this month whichever day the suite runs.
    const thisMonth = now().toDateString();
    // The first of last month, which is in the previous month on every day of
    // every month.
    const lastMonth = now().subMonth().startOfMonth().toDateString();

    await book('Salary', 400000, thisMonth);
    await book('Rent', -150000, thisMonth);
    await book('Groceries', -60000, thisMonth);
    // The refund, booked to the category it came back from: it nets against
    // groceries rather than disappearing or crossing over to income (#987).
    await book('Groceries', 18000, thisMonth);
    await book('To Savings', -70000, thisMonth);

    await book('Salary', 350000, lastMonth);
    await book('Rent', -120000, lastMonth);
}

/**
 * The period is passed in the URL rather than left to the browser's clock, so a
 * run that straddles midnight on the 1st still looks at the month it seeded.
 */
function currentCashflowPeriod(): string {
    return now().toMonthString();
}

test("shows this month's income, expenses and net, and what was set aside", async ({
    page,
}) => {
    const user = await createUser({ currency_code: 'USD' }, 'onboarded');
    await seedCashflowReader(user);

    await loginAs(page, user);

    await page.goto(`/cashflow?period=${currentCashflowPeriod()}`);

    await see(page, 'Track your income, expenses, and savings');
    await see(page, 'Net Cashflow');
    await see(page, '$2,080');
    await see(page, '$4,000');
    await see(page, '$1,920');
    // The transfer to savings, on its own card rather than counted as spending.
    await see(page, 'Saved & Invested');
    await see(page, '$700');
});

test('lists the categories behind the month and nets a refund into its own', async ({
    page,
}) => {
    const user = await createUser({ currency_code: 'USD' }, 'onboarded');
    await seedCashflowReader(user);

    await loginAs(page, user);

    await page.goto(`/cashflow?period=${currentCashflowPeriod()}`);

    await see(page, 'Expense Categories');
    await see(page, 'Rent');
    await see(page, '$1,500');
    // $600 spent and $180 back is a $420 row, not a $600 one and not a
    // category that vanished from the list.
    await see(page, 'Groceries');
    await see(page, '$420');
    await see(page, 'Income Sources');
    await see(page, 'Salary');
});

test('draws the money flow for the month', async ({ page }) => {
    const user = await createUser({ currency_code: 'USD' }, 'onboarded');
    await seedCashflowReader(user);

    await loginAs(page, user);

    await page.goto(`/cashflow?period=${currentCashflowPeriod()}`);

    await see(page, 'Money Flow');
    await expect(
        page.locator('[data-testid="cashflow-sankey"] .recharts-surface'),
    ).toBeAttached();
    await dontSee(page, 'No cashflow data for this period');
});

test('walks back to the previous month and returns', async ({ page }) => {
    const user = await createUser({ currency_code: 'USD' }, 'onboarded');
    await seedCashflowReader(user);

    await loginAs(page, user);

    await page.goto(`/cashflow?period=${currentCashflowPeriod()}`);

    await see(page, '$2,080');
    await page.locator('[aria-label="Previous period"]').click();
    // Last month: $3,500 in, $1,200 out.
    await see(page, '$2,300');
    await see(page, '$3,500');
    await see(page, '$1,200');
    await dontSee(page, '$2,080');
    await page.locator('[aria-label="Next period"]').click();
    await see(page, '$2,080');
    await see(page, '$4,000');
});

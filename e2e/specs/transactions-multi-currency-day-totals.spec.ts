import {
    config,
    createAccount,
    createExchangeRate,
    createTransaction,
    createUser,
    dontSee,
    expect,
    expectScript,
    loginAs,
    type Row,
    see,
    test,
} from '../support';

/**
 * The day headers of a list holding movements in more than one currency: each
 * day counts every movement and adds them up in the user's currency, at that
 * day's rate.
 *
 * Every day the list shows has a rate row seeded, so no conversion reaches the
 * provider fake. Rates are EUR-based, `usd => 2.0` reading as 1 EUR = 2 USD.
 *
 * - May 18: 1 EUR row and 3 USD rows at 3.0. Both lists sum the dollars
 *   before converting them (-30.00 USD → -10.00 EUR), where converting row by
 *   row would round each third down and land on -9.99.
 * - May 12: 1 EUR row and 1 USD row on a day whose rates hold no dollar, so
 *   the total is unknown while the count is not.
 * - May 6: 30 EUR rows and 30 USD rows at 2.0, more than the first page of
 *   fifty holds after the two days above it. The cut lands thousands of
 *   pixels down, so the infinite-scroll sentinel stays out of reach whatever
 *   the viewport and the first page is all the list holds.
 */
let user: Row;
let euroAccount: Row;
let dollarAccount: Row;

test.beforeEach(async ({ page }) => {
    // Bypass the Stripe-backed subscription gate; gating itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    user = await createUser({ currency_code: 'EUR' }, 'onboarded');
    euroAccount = await createAccount({
        user_id: user.id,
        name: 'Euro Checking',
        currency_code: 'EUR',
        type: 'checking',
    });
    dollarAccount = await createAccount({
        user_id: user.id,
        name: 'Dollar Card',
        currency_code: 'USD',
        type: 'checking',
    });

    await seedEuroRates('2026-05-18', { eur: 1, usd: 3 });
    await seedEuroRates('2026-05-12', { eur: 1, gbp: 0.5 });
    await seedEuroRates('2026-05-06', { eur: 1, usd: 2 });

    await movementOn('Bakery in Madrid', -1000, '2026-05-18', euroAccount);
    for (const index of [1, 2, 3]) {
        await movementOn(
            `Diner in Boston ${index}`,
            -1000,
            '2026-05-18',
            dollarAccount,
        );
    }

    await movementOn('Metro in Madrid', -500, '2026-05-12', euroAccount);
    await movementOn('Subway in New York', -3000, '2026-05-12', dollarAccount);

    for (let index = 1; index <= 30; index++) {
        await movementOn(
            `Market stall ${index}`,
            -100,
            '2026-05-06',
            euroAccount,
        );
        await movementOn(
            `Coffee cart ${index}`,
            -200,
            '2026-05-06',
            dollarAccount,
        );
    }

    await loginAs(page, user);
});

async function seedEuroRates(
    date: string,
    rates: Record<string, number>,
): Promise<void> {
    await createExchangeRate({
        base_currency: 'eur',
        date: date,
        rates: rates,
    });
}

async function movementOn(
    description: string,
    amount: number,
    date: string,
    account: Row,
): Promise<Row> {
    return await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: null,
        description: description,
        notes: null,
        amount: amount,
        currency_code: account.currency_code,
        transaction_date: date,
    });
}

function dayHeaderSelector(day: string): string {
    return `[data-testid="transaction-day-header"]:has-text("${day}")`;
}

test('adds up each day of /transactions in the user currency, at the day rate', async ({
    page,
}) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/transactions');

    await expect(
        page.locator(
            '[data-testid="transaction-list-layout"][data-layout="table"]',
        ),
    ).toBeAttached();
    await see(page, 'Bakery in Madrid');
    await see(page, '50 transactions loaded');
    await expect(
        page.locator(dayHeaderSelector('May 18')).getByText('4 transactions'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 18')).getByText('-€20.00'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 12')).getByText('2 transactions'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 12')).getByText('—'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 12')).getByText('€'),
    ).toHaveCount(0);
    // 44 of its 60 rows made the first page; the header counts them all.
    await expect(
        page.locator(dayHeaderSelector('May 6')).getByText('60 transactions'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 6')).getByText('-€60.00'),
    ).toBeVisible();
    await see(page, '50 transactions loaded');
});

test('adds up each day of the compact list on a phone', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/transactions');

    await expect(
        page.locator(
            '[data-testid="transaction-list-layout"][data-layout="list"]',
        ),
    ).toBeAttached();
    await see(page, 'Bakery in Madrid');
    await expect(
        page.locator(dayHeaderSelector('May 18')).getByText('-€20.00'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 12')).getByText('—'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 12')).getByText('€'),
    ).toHaveCount(0);
    await expect(
        page.locator(dayHeaderSelector('May 6')).getByText('-€60.00'),
    ).toBeVisible();
    await expectScript(
        page,
        'document.documentElement.scrollWidth <= window.innerWidth',
    );
});

test('adds up each day of a dollar account in the user currency', async ({
    page,
}) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/accounts/${dollarAccount.id}`);

    // This list holds its rows in memory and converts each day's dollars in
    // the browser, so the "—" below only means something once a conversion
    // has come back.
    await see(page, 'Subway in New York');
    await dontSee(page, 'Bakery in Madrid');
    await expect(
        page.locator(dayHeaderSelector('May 6')).getByText('30 transactions'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 6')).getByText('-€30.00'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 12')).getByText('1 transaction'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 12')).getByText('—'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 12')).getByText('€'),
    ).toHaveCount(0);
    // The day's dollars convert as one sum, as on /transactions, so no
    // third of a euro rounds on its own into -€9.99.
    await expect(
        page.locator(dayHeaderSelector('May 18')).getByText('3 transactions'),
    ).toBeVisible();
    await expect(
        page.locator(dayHeaderSelector('May 18')).getByText('-€10.00'),
    ).toBeVisible();
});

import {
    createAccount,
    createAccountBalance,
    createRealEstateDetail,
    createUser,
    dontSee,
    expect,
    expectPath,
    fillAmount,
    loginAs,
    now,
    type Row,
    see,
    test,
} from '../support';

let user: Row;

test.beforeEach(async ({ page }) => {
    // The form opens on the currency the reader already keeps their money in,
    // so there is no currency to pick here and no placeholder to click: it is
    // set on the user instead, and every figure below is in it.
    user = await createUser({ currency_code: 'EUR' }, 'onboarded');
    await loginAs(page, user);
});

test('manual revaluation percentage is preserved when balance changes', async ({
    page,
}) => {
    await page.goto('/accounts');

    await see(page, 'Create Account');
    await page.getByText('Create Account', { exact: true }).first().click();
    await see(page, 'Manual');
    await page.getByText('Manual', { exact: true }).first().click();
    await page
        .getByText('Select account type', { exact: true })
        .first()
        .click();
    await page.locator('[role="option"]:has-text("Real Estate")').click();
    await see(page, 'Property Type');
    await see(page, 'Purchase Price');
    await see(page, 'Purchase Date');
    await see(page, 'Annual Revaluation (%)');

    // Set purchase data so auto-calc fires initially
    await fillAmount(page, '#purchase_price', '200000');
    await page.locator('#purchase_price').press('Tab');
    await page
        .locator('#purchase_date')
        .fill(now().subMonths(24).toDateString());
    await page.locator('#purchase_date').press('Tab');
    await fillAmount(page, '#balance', '240000');
    await page.locator('#balance').press('Tab');

    await expect(page.locator('#revaluation_percentage')).not.toHaveValue('');

    // Override revaluation % manually
    await page.locator('#revaluation_percentage').clear();
    await page.locator('#revaluation_percentage').fill('5.00');

    // Change balance — manual override should survive
    await fillAmount(page, '#balance', '250000');
    await page.locator('#balance').press('Tab');
    await page.waitForTimeout(1000);

    await expect(page.locator('#revaluation_percentage')).toHaveValue('5.00');
});

test('balance chart shows historical data after account creation', async ({
    page,
}) => {
    const purchaseDate = now().startOfDay().subMonths(6).toDateString();

    const account = await createAccount(
        { user_id: user.id, currency_code: 'EUR' },
        'realEstate',
    );

    await createRealEstateDetail({
        account_id: account.id,
        purchase_price: 20000000,
        purchase_date: purchaseDate,
    });

    // Seed historical balances so the chart has data
    await createAccountBalance({
        account_id: account.id,
        balance_date: purchaseDate,
        balance: 20000000,
    });
    await createAccountBalance({
        account_id: account.id,
        balance_date: now().toDateString(),
        balance: 24000000,
    });

    await page.goto(`/accounts/${account.id}`);

    await see(page, 'Market value evolution');
    await dontSee(page, 'No market value data available');
});

test('edit dialog pre-fills purchase date in correct format', async ({
    page,
}) => {
    const purchaseDate = '2023-06-15';

    const account = await createAccount(
        { user_id: user.id, currency_code: 'EUR' },
        'realEstate',
    );

    await createRealEstateDetail({
        account_id: account.id,
        purchase_date: purchaseDate,
    });

    await page.goto('/accounts');

    await see(page, account.name);
    await page.getByText(account.name, { exact: true }).first().click();
    await page.locator('[aria-label="More options"]').click();
    await page.locator('[role="menuitem"]:has-text("Edit…")').click();
    await see(page, `Edit ${account.name}`);
    await page.locator('[role="tab"]:has-text("Property")').click();
    await expect(page.locator('#edit_purchase_date')).toHaveValue(purchaseDate);
});

test('stays on the accounts page after creating an account', async ({
    page,
}) => {
    await page.goto('/accounts');

    await see(page, 'Create Account');
    await page.getByText('Create Account', { exact: true }).first().click();
    await see(page, 'Manual');
    await page.getByText('Manual', { exact: true }).first().click();
    await page.locator('#display_name').fill('Test Redirect Account');
    await page
        .getByText('Select account type', { exact: true })
        .first()
        .click();
    await page.locator('[role="option"]:has-text("Real Estate")').click();
    await page
        .getByText('Select property type', { exact: true })
        .first()
        .click();
    await page.locator('[role="option"]:has-text("Residential")').click();
    await page.getByText('Create', { exact: true }).first().click();
    await dontSee(
        page,
        'Create a bank account, loan, or property to track it manually.',
    );
    await expectPath(page, '/accounts');
});

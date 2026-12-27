import {
    count,
    createAccount,
    createAccountBalance,
    createBank,
    createLoanDetail,
    createRealEstateDetail,
    createUser,
    dontSee,
    expect,
    fresh,
    loginAs,
    row,
    see,
    test,
    update,
} from '../support';

test('shows empty state when no accounts exist', async ({ page }) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'Accounts');
    await see(page, 'No accounts yet');
});

test('shows account cards for existing accounts', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'Test Bank', logo: null });

    await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'My Checking',
        type: 'checking',
        currency_code: 'USD',
    });

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'Accounts');
    await see(page, 'My Checking');
    await see(page, 'Test Bank');
});

test('can navigate to account details page', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'Nav Bank', logo: null });

    await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Navigable Account',
        type: 'checking',
        currency_code: 'USD',
    });

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'Navigable Account');
    await page.getByText('Details →', { exact: true }).first().click();
    await see(page, 'Update balance');
    await see(page, 'Nav Bank');
});

test('can update and view balance history from account details page', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    await update(user, { currency_code: 'EUR' });
    const bank = await createBank({ name: 'Balance Bank', logo: null });

    const account = await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Tracked Checking',
        type: 'checking',
        currency_code: 'EUR',
    });

    await createAccountBalance({
        account_id: account.id,
        balance_date: '2024-01-01',
        balance: 10000000,
    });

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'Tracked Checking');
    await page.getByText('Details →', { exact: true }).first().click();
    await page
        .locator('[data-slot="page-header"] button:has-text("Update balance")')
        .click();
    await expect(page.locator('#balance-amount')).toHaveValue('100000.00');
    await page.locator('#balance-amount').fill('120000.00');
    await page.locator('#balance-date').click();
    await page.locator('#balance-date').fill('2024-02-01');
    await page.locator('button[type="submit"]:has-text("Save")').click();
    await page.locator('button[aria-label="More options"]').click();
    await see(page, 'Import balances');
    await page.getByText('See balances', { exact: true }).first().click();
    await see(page, 'Balance History');
    await see(page, 'Feb 1, 2024');
    await see(page, 'Jan 1, 2024');

    expect(
        await count('account_balances', {
            account_id: account.id,
            balance_date: '2024-02-01',
            balance: 12000000,
        }),
    ).toBeGreaterThan(0);
});

test('can link and unlink a loan from the real estate details page', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    await createBank({ name: 'Property Bank', logo: null });
    const loanBank = await createBank({ name: 'Mortgage Bank', logo: null });

    const property = await createAccount({
        user_id: user.id,
        bank_id: null,
        name: 'Beach Condo',
        type: 'real_estate',
        currency_code: 'EUR',
    });

    await createAccountBalance({
        account_id: property.id,
        balance_date: '2024-01-01',
        balance: 30000000,
    });

    await createRealEstateDetail({
        account_id: property.id,
        property_type: 'residential',
        address: 'Ocean Avenue 1',
        linked_loan_account_id: null,
    });

    const loan = await createAccount({
        user_id: user.id,
        bank_id: loanBank.id,
        name: 'Beach Mortgage',
        type: 'loan',
        currency_code: 'EUR',
    });

    await createLoanDetail({
        account_id: loan.id,
        annual_interest_rate: 3.1,
        loan_term_months: 300,
        original_amount: 22000000,
        start_date: '2024-01-01',
    });

    await createAccountBalance({
        account_id: loan.id,
        balance_date: '2024-01-01',
        balance: 20000000,
    });

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'Beach Condo');
    await page.getByText('Details →', { exact: true }).first().click();
    await see(page, 'Property Details');
    await dontSee(page, 'Linked Mortgage / Loan');
    await page.getByText('Edit', { exact: true }).first().click();
    // The property card opens the edit dialog on its tab; the loan link
    // lives on the mortgage one.
    await see(page, 'Edit Beach Condo');
    await page.locator('[role="tab"]:has-text("Mortgage")').click();
    await page.locator('#edit_linked_loan_account_id').click();
    await page.locator('[role="option"]:has-text("Beach Mortgage")').click();
    await expect(page.locator('#edit_loan_term_months')).toHaveValue('300');
    await page.locator('button[type="submit"]:has-text("Save")').click();
    await dontSee(page, 'Edit Beach Condo');
    await see(page, 'Linked Mortgage / Loan');
    await see(page, 'Beach Mortgage (Mortgage Bank)');
    await page.locator('[aria-label="More options"]').click();
    await page.locator('[role="menuitem"]:has-text("Edit…")').click();
    await page.locator('[role="tab"]:has-text("Mortgage")').click();
    await page.locator('#edit_linked_loan_account_id').click();
    await page.locator('[role="option"]:has-text("No linked loan")').click();
    await page.locator('button[type="submit"]:has-text("Save")').click();
    await dontSee(page, 'Edit Beach Condo');
    await dontSee(page, 'Beach Mortgage (Mortgage Bank)');

    const detail = await row('real_estate_details', {
        account_id: property.id,
    });

    expect(detail).not.toBeNull();
    expect((await fresh(detail)).linked_loan_account_id).toBeNull();
});

test('does not show other users accounts', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const otherUser = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'Shared Bank', logo: null });

    await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'My Own Account',
        type: 'checking',
        currency_code: 'USD',
    });
    await createAccount({
        user_id: otherUser.id,
        bank_id: bank.id,
        name: 'Someone Elses Account',
        type: 'checking',
        currency_code: 'USD',
    });

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'My Own Account');
    await dontSee(page, 'Someone Elses Account');
});

import {
    config,
    count,
    createAccount,
    createAccountViaUI,
    createBank,
    createBankingConnection,
    createUser,
    credentialsRejected,
    dontSee,
    expect,
    expectPath,
    loginAs,
    now,
    type Page,
    row,
    rows,
    see,
    test,
} from '../support';

async function createManualAccountTypeViaUi(
    page: Page,
    displayName: string,
    bankName: string,
    type: string,
    currency: string = 'EUR',
    balance: string | null = null,
): Promise<void> {
    await see(page, 'View and manage your bank accounts');
    await page.getByText('Create Account', { exact: true }).first().click();
    await see(page, 'Manual');
    await page.getByText('Manual', { exact: true }).first().click();
    await page.locator('#display_name').fill(displayName);
    await page.locator('[data-testid="bank-select"]').click();
    await page.locator('input[placeholder="Search bank..."]').fill(bankName);
    await page.getByText(bankName, { exact: true }).first().click();
    await page.locator('button[name="type"]').click();
    await page.locator(`[role="option"]:has-text("${type}")`).click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator(`[role="option"]:has-text("${currency}")`).click();

    if (balance !== null) {
        await page.locator('#balance').fill(balance);
    }

    await page.locator('[data-testid="submit-account"]').click();
    await dontSee(
        page,
        'Create a bank account, loan, or property to track it manually.',
    );
}

test('redirects free users to subscribe when reconnecting a bank connection', async ({
    page,
}) => {
    await config({ 'subscriptions.enabled': true });

    const user = await createUser({}, 'onboarded');
    await createBankingConnection(
        {
            user_id: user.id,
            provider: 'enablebanking',
            aspsp_name: 'CaixaBank',
            aspsp_country: 'ES',
            error_message:
                'Authentication failed. Your credentials may have expired or been revoked.',
        },
        credentialsRejected,
    );

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'Connections');
    await see(page, 'Reconnect');
    await page.getByText('Reconnect', { exact: true }).first().click();
    await expectPath(page, '/subscribe');
});

test('can create a new bank account', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'My Bank', logo: null });

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'View and manage your bank accounts');
    await page.getByText('Create Account', { exact: true }).first().click();
    await see(page, 'Manual');
    await page.getByText('Manual', { exact: true }).first().click();
    await page.locator('#display_name').fill('My Savings Account');
    await page.locator('[data-testid="bank-select"]').click();
    await page.locator('input[placeholder="Search bank..."]').fill('My Bank');
    await page.getByText('My Bank', { exact: true }).first().click();
    await page.locator('button[name="type"]').click();
    await page.locator('[role="option"]:has-text("Savings")').click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator('[role="option"]:has-text("EUR")').click();
    await page.locator('[data-testid="submit-account"]').click();
    await dontSee(
        page,
        'Create a bank account, loan, or property to track it manually.',
    );

    expect(
        await count('accounts', {
            user_id: user.id,
            bank_id: bank.id,
            type: 'savings',
            currency_code: 'EUR',
        }),
    ).toBeGreaterThan(0);
});

test('can create a manual account without a bank', async ({ page }) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'View and manage your bank accounts');
    await page.getByText('Create Account', { exact: true }).first().click();
    await see(page, 'Manual');
    await page.getByText('Manual', { exact: true }).first().click();
    await see(page, 'Bank (optional)');
    await page.locator('#display_name').fill('Cash');
    await page.locator('button[name="type"]').click();
    await page.locator('[role="option"]:has-text("Checking")').click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator('[role="option"]:has-text("EUR")').click();
    await page.locator('[data-testid="submit-account"]').click();
    await dontSee(
        page,
        'Create a bank account, loan, or property to track it manually.',
    );

    await page.goto('/accounts');

    await see(page, 'Cash');

    expect(
        await count('accounts', {
            user_id: user.id,
            bank_id: null,
            name: 'Cash',
            type: 'checking',
            currency_code: 'EUR',
        }),
    ).toBeGreaterThan(0);
});

test('can create a loan account with balance and loan details', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    await createBank({ name: 'Mortgage Bank', logo: null });

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'View and manage your bank accounts');
    await page.getByText('Create Account', { exact: true }).first().click();
    await see(page, 'Manual');
    await page.getByText('Manual', { exact: true }).first().click();
    await page.locator('#display_name').fill('Home Mortgage');
    await page.locator('[data-testid="bank-select"]').click();
    await page
        .locator('input[placeholder="Search bank..."]')
        .fill('Mortgage Bank');
    await page.getByText('Mortgage Bank', { exact: true }).first().click();
    await page.locator('button[name="type"]').click();
    await page.locator('[role="option"]:has-text("Loan")').click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator('[role="option"]:has-text("EUR")').click();
    await page.locator('#balance').fill('180000');
    await page.locator('#annual_interest_rate').fill('3.5');
    await page.locator('#loan_term_months').fill('360');
    await page.locator('#loan_start_date').fill('2024-01-01');
    await page.locator('#original_amount').fill('250000');
    await page.locator('[data-testid="submit-account"]').click();
    await dontSee(
        page,
        'Create a bank account, loan, or property to track it manually.',
    );

    const loan = await row('accounts', { user_id: user.id, type: 'loan' });

    expect(loan).not.toBeNull();
    expect(loan.currency_code).toBe('EUR');
    const balances = await rows(
        'account_balances',
        { account_id: loan.id },
        'balance_date',
    );
    expect(balances.length).toBeGreaterThan(1);
    expect(balances[0].balance).toBe(25000000);
    expect(balances.at(-1)?.balance).toBe(18000000);

    const detail = await row('loan_details', { account_id: loan.id });
    expect(detail.loan_term_months).toBe(360);
    expect(String(detail.annual_interest_rate)).toBe('3.500');
    expect(detail.original_amount).toBe(25000000);
});

const REMAINING_TYPES: Record<string, [string, string, string | null]> = {
    'credit card': ['Credit Card', 'credit_card', null],
    investment: ['Investment', 'investment', '125000'],
    retirement: ['Retirement / Pension', 'retirement', '250000'],
    others: ['Others', 'others', null],
};

for (const [name, [typeLabel, type, balance]] of Object.entries(
    REMAINING_TYPES,
)) {
    test(`can create the remaining manual account types (${name})`, async ({
        page,
    }) => {
        const user = await createUser({}, 'onboarded');
        await createBank({ name: 'Coverage Bank', logo: null });

        await loginAs(page, user);

        await page.goto('/accounts');

        await createManualAccountTypeViaUi(
            page,
            `${typeLabel} Coverage Account`,
            'Coverage Bank',
            typeLabel,
            'EUR',
            balance,
        );

        const account = await row('accounts', { user_id: user.id, type: type });

        expect(account).not.toBeNull();
        expect(account.currency_code).toBe('EUR');

        expect(
            await count('account_balances', { account_id: account.id }),
        ).toBe(balance === null ? 0 : 1);
    });
}

test('can create a real estate account linked to an existing loan', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');

    const loanBank = await createBank({
        name: 'Linked Mortgage Bank',
        logo: null,
    });

    const loanAccount = await createAccount({
        user_id: user.id,
        bank_id: loanBank.id,
        name: 'Primary Mortgage',
        type: 'loan',
        currency_code: 'EUR',
    });

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'View and manage your bank accounts');
    await page.getByText('Create Account', { exact: true }).first().click();
    await see(page, 'Manual');
    await page.getByText('Manual', { exact: true }).first().click();
    await page.locator('#display_name').fill('City Apartment');
    await page.locator('button[name="type"]').click();
    await page.locator('[role="option"]:has-text("Real Estate")').click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator('[role="option"]:has-text("EUR")').click();
    await page.locator('#balance').fill('320000');
    await page.locator('button[name="property_type"]').click();
    await page.locator('[role="option"]:has-text("Residential")').click();
    await page.locator('#address').fill('123 Linked Street');
    await page.locator('#purchase_price').fill('275000');
    await page.locator('#purchase_date').fill('2024-02-01');
    await page.locator('#area_value').fill('82');
    await page.locator('button[name="area_unit"]').click();
    await page.locator('[role="option"]:has-text("m²")').click();
    await page.locator('button[name="linked_loan_account_id"]').click();
    await page.locator('[role="option"]:has-text("Primary Mortgage")').click();
    await page.locator('#notes').fill('Main residence');
    await page.locator('#revaluation_percentage').fill('2.5');
    await page.locator('[data-testid="submit-account"]').click();
    await dontSee(
        page,
        'Create a bank account, loan, or property to track it manually.',
    );

    const account = await row('accounts', {
        user_id: user.id,
        type: 'real_estate',
    });

    expect(account).not.toBeNull();
    // Historical balances are generated from purchase_date (2024-02-01) to today
    expect(
        await count('account_balances', { account_id: account.id }),
    ).toBeGreaterThan(1);
    expect(
        (
            await row('account_balances', {
                account_id: account.id,
                balance_date: now().toDateString(),
            })
        ).balance,
    ).toBe(32000000);

    const detail = await row('real_estate_details', { account_id: account.id });

    expect(detail).not.toBeNull();
    expect(detail.linked_loan_account_id).toBe(loanAccount.id);
    expect(detail.address).toBe('123 Linked Street');
});

test('can edit an existing account from its page', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    await createBank({ name: 'Edit Bank', logo: null });

    await loginAs(page, user);

    await page.goto('/accounts');

    // Create account via UI to ensure it syncs to IndexedDB
    await createAccountViaUI(
        page,
        'Old Account Name',
        'Edit Bank',
        'Checking',
        'USD',
    );

    await page.goto('/accounts');

    await page.getByText('Old Account Name', { exact: true }).first().click();
    await page.locator('[aria-label="More options"]').click();
    await page.locator('[role="menuitem"]:has-text("Edit…")').click();
    await see(page, 'Edit Account');
    await page.locator('#display_name').fill('Updated Account Name');
    await page.locator('button[type="submit"]:has-text("Save")').click();
    await dontSee(page, 'Edit Account');

    await page.goto('/accounts');

    await see(page, 'Updated Account Name');
});

test('can clear the bank of an existing account via the edit dialog', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    await createBank({ name: 'Clear Bank', logo: null });

    await loginAs(page, user);

    await page.goto('/accounts');

    await createAccountViaUI(page, 'Wallet', 'Clear Bank', 'Checking', 'EUR');

    await page.goto('/accounts');

    await page.getByText('Wallet', { exact: true }).first().click();
    await page.locator('[aria-label="More options"]').click();
    await page.locator('[role="menuitem"]:has-text("Edit…")').click();
    await see(page, 'Edit Account');
    await page.locator('[data-testid="bank-select"]').click();
    await page.locator('[role="option"]:has-text("No bank")').click();
    await page.locator('button[type="submit"]:has-text("Save")').click();
    await dontSee(page, 'Edit Account');

    expect(
        await count('accounts', {
            user_id: user.id,
            name: 'Wallet',
            bank_id: null,
        }),
    ).toBeGreaterThan(0);
});

test('can delete an account from its page', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    await createBank({ name: 'Delete Bank', logo: null });

    await loginAs(page, user);

    await page.goto('/accounts');

    // Create account via UI to ensure it syncs to IndexedDB
    await createAccountViaUI(
        page,
        'Account To Delete',
        'Delete Bank',
        'Checking',
        'USD',
    );

    await page.goto('/accounts');

    await page.getByText('Account To Delete', { exact: true }).first().click();
    await page.locator('[aria-label="More options"]').click();
    await page.locator('[role="menuitem"]:has-text("Edit…")').click();
    await page.getByText('Delete account', { exact: true }).first().click();
    await see(page, 'Delete Account');
    await page.locator('#confirm').fill('DELETE');
    await page.locator('button[type="submit"]:has-text("Delete")').click();
    await see(page, 'No accounts yet');

    await page.goto('/accounts');

    await see(page, 'No accounts yet');
    await dontSee(page, 'Account To Delete');
});

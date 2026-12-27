import {
    count,
    createAccount,
    createBank,
    createCategory,
    createTransaction,
    createUser,
    dontSee,
    expect,
    expectScript,
    fresh,
    loginAs,
    see,
    test,
} from '../support';

test('offers adding a transaction above the list, not in the app header', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    await createAccount({ user_id: user.id, type: 'checking' });

    await loginAs(page, user);

    await page.goto('/dashboard');
    await expect(
        page.locator('[data-testid="add-transaction-button"]'),
    ).toHaveCount(0);

    await page.goto('/transactions');
    await expect(
        page.locator('[data-testid="add-transaction-button"]'),
    ).toBeAttached();
    await expect(
        page.locator(
            '[data-testid="page-header"] [data-testid="add-transaction-button"]',
        ),
    ).toHaveCount(0);
});

test('shows newly created labels in the transaction label dropdown without refreshing', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'Label Bank' });
    await createCategory({ user_id: user.id, name: 'Sports' });
    await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Label Account',
        currency_code: 'USD',
        type: 'checking',
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await page.locator('[data-testid="add-transaction-button"]').click();
    await see(page, 'Create Transaction');
    // The account, category and label fields open behind the reveal.
    await page.locator('[data-testid="toggle-more-options"]').click();
    await page.locator('[data-testid="label-combobox-trigger"]').click();
    await page
        .locator('input[placeholder="Search or create labels..."]')
        .fill('Padel');
    await see(page, 'Create "Padel"');
    await page.locator('[data-testid="label-create-option"]').click();
    await see(page, 'Padel');
    await expect(
        page.locator('[data-testid="label-option"][data-label-name="Padel"]'),
    ).toBeAttached();

    expect(
        await count('labels', {
            user_id: user.id,
            name: 'Padel',
            deleted_at: null,
        }),
    ).toBeGreaterThan(0);
});

test('shows empty state when no transactions exist', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    await createCategory({ user_id: user.id });
    await createAccount({ user_id: user.id });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await see(page, 'No transactions found');
});

test('can edit an existing transaction from the list', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'Edit Tx Bank' });
    const category = await createCategory({
        user_id: user.id,
        name: 'Groceries',
    });
    const replacementCategory = await createCategory({
        user_id: user.id,
        name: 'Dining Out',
    });
    const account = await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Editing Account',
        currency_code: 'USD',
        type: 'checking',
    });

    const transaction = await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: category.id,
        description: 'Original transaction note',
        amount: -3200,
        notes: 'Original note',
        source: 'manually_created',
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await see(page, 'Original transaction note');
    await page
        .getByText('Original transaction note', { exact: true })
        .first()
        .click();
    await see(page, 'Edit Transaction');
    await page.locator('#description').fill('Updated dinner transaction');
    await page.locator('[data-testid="category-select"]').click();
    await page.getByText('Dining Out', { exact: true }).first().click();
    await page.locator('#notes').fill('Updated note for browser test');
    await page.locator('[data-testid="submit-transaction"]').click();
    await dontSee(page, 'Edit Transaction');
    await see(page, 'Updated dinner transaction');
    await see(page, 'Dining Out');

    const updatedTransaction = await fresh(transaction);

    expect(updatedTransaction.description).toBe('Updated dinner transaction');
    expect(updatedTransaction.notes).toBe('Updated note for browser test');
    expect(updatedTransaction.category_id).toBe(replacementCategory.id);
});

test('opens the notes and saves an edit from the keyboard', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'Shortcut Bank' });
    const category = await createCategory({
        user_id: user.id,
        name: 'Eating Out',
    });
    const account = await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Shortcut Account',
        currency_code: 'USD',
        type: 'checking',
    });

    const transaction = await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: category.id,
        description: 'Keyboard lunch',
        amount: -1500,
        notes: null,
        source: 'manually_created',
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Keyboard lunch');
    await page.getByText('Keyboard lunch', { exact: true }).first().click();
    await see(page, 'Edit Transaction');
    // N reveals the notes and puts the cursor in them, without typing the n.
    await page.locator('[data-slot="dialog-content"]').press('n');
    await expectScript(page, 'document.activeElement.id', 'notes');
    await expect(page.locator('#notes')).toHaveValue('');
    await page.locator('#notes').fill('Paid with the team card');
    // ⌘⏎ on a Mac, Ctrl+Enter elsewhere: whichever the browser runs on.
    await page.locator('#notes').press('ControlOrMeta+Enter');
    await dontSee(page, 'Edit Transaction');

    expect((await fresh(transaction)).notes).toBe('Paid with the team card');
});

test('can delete a transaction from the actions menu', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'Delete Tx Bank' });
    const category = await createCategory({
        user_id: user.id,
        name: 'Household',
    });
    const account = await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Delete Account',
        currency_code: 'USD',
        type: 'checking',
    });

    const transaction = await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: category.id,
        description: 'Disposable transaction',
        amount: -1500,
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await see(page, 'Disposable transaction');
    await page.locator('button:has-text("Open menu")').click();
    await page.getByText('Delete', { exact: true }).first().click();
    await see(page, 'Delete Transaction');
    await page.locator('button:has-text("Delete")').click();
    await dontSee(page, 'Disposable transaction');

    expect((await fresh(transaction)).deleted_at).not.toBeNull();
});

test('keeps the account page up when a fifth year digit is typed into the date', async ({
    page,
}) => {
    // Without a max, Chromium lets the year segment of a date input take six
    // digits, so the field could hold "20266-10-01" — a value date-fns' parseISO
    // rejects. Formatting that Invalid Date threw during render (Sentry
    // PHP-LARAVEL-5G) and the page fell to the error boundary.
    const user = await createUser({}, 'onboarded');
    const account = await createAccount({
        user_id: user.id,
        name: 'Date Typo Account',
        currency_code: 'USD',
        type: 'checking',
    });

    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        description: 'Typo-prone transaction',
        amount: -1500,
        transaction_date: '2026-09-15',
        source: 'manually_created',
    });

    await loginAs(page, user);

    await page.goto(`/accounts/${account.id}`);

    await see(page, 'Typo-prone transaction');
    await page
        .getByText('Typo-prone transaction', { exact: true })
        .first()
        .click();
    await see(page, 'Edit Transaction');
    await page.locator('#date').pressSequentially('100120266', { delay: 50 });
    await dontSee(page, 'Something went wrong.');
    await see(page, 'Edit Transaction');

    expect(await page.locator('#date').inputValue()).toMatch(
        /^\d{4}-\d{2}-\d{2}$/,
    );
});

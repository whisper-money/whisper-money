import {
    count,
    createAccount,
    createCategory,
    createUser,
    dontSee,
    expect,
    expectPath,
    fillAmount,
    loginAs,
    see,
    test,
} from '../support';

test('formats amount on blur', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    await createCategory({ user_id: user.id });
    // A checking account: the add button is off for a user whose only account cannot hold a transaction.
    await createAccount({ user_id: user.id, type: 'checking' });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await page.locator('[data-testid="add-transaction-button"]').click();
    await fillAmount(page, '#amount', '1234.5');
    await page.locator('#description').click();
    await expect(page.locator('#amount')).toHaveValue('1,234.50');
});

test('accepts comma as decimal separator', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    await createCategory({ user_id: user.id });
    // A checking account: the add button is off for a user whose only account cannot hold a transaction.
    await createAccount({ user_id: user.id, type: 'checking' });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await page.locator('[data-testid="add-transaction-button"]').click();
    await fillAmount(page, '#amount', '10,50');
    await page.locator('#description').click();
    await expect(page.locator('#amount')).toHaveValue('10.50');
});

test('can create a transaction with amount input', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const category = await createCategory({ user_id: user.id });
    await createAccount({
        user_id: user.id,
        name: 'Test Checking',
        currency_code: 'USD',
        type: 'checking',
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await page.locator('[data-testid="add-transaction-button"]').click();
    await see(page, 'Transaction');
    await page.locator('#description').fill('Test Transaction');
    await fillAmount(page, '#amount', '123.45');
    // The account, category and label fields open behind the reveal.
    await page.locator('[data-testid="toggle-more-options"]').click();
    await page.locator('[data-testid="account-select"]').click();
    await see(page, 'Test Checking');
    await page.locator('[role="option"]:has-text("Test Checking")').click();
    await page.locator('[data-testid="category-select"]').click();
    await page.getByText(category.name, { exact: true }).first().click();
    await page.locator('[data-testid="submit-transaction"]').click();
    // The toast waits for the server's answer. The button's own label is
    // gone as soon as it reads "Saving...", before the request is served.
    await see(page, 'Transaction created successfully');
    await dontSee(page, 'Create Transaction');
    await expectPath(page, '/transactions');
    await see(page, 'Test Transaction');
    await see(page, '$123.45');

    // The type toggle defaults to Expense, so a typed 123.45 stores negative.
    expect(
        await count('transactions', { user_id: user.id, amount: -12345 }),
    ).toBeGreaterThan(0);
});

test('commits the amount when pressing enter', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const category = await createCategory({ user_id: user.id });
    await createAccount({
        user_id: user.id,
        name: 'Test Checking',
        currency_code: 'USD',
        type: 'checking',
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await page.locator('[data-testid="add-transaction-button"]').click();
    await page.locator('#description').fill('Test Transaction Enter');
    // The account, category and label fields open behind the reveal.
    await page.locator('[data-testid="toggle-more-options"]').click();
    await page.locator('[data-testid="account-select"]').click();
    await see(page, 'Test Checking');
    await page.locator('[role="option"]:has-text("Test Checking")').click();
    await page.locator('[data-testid="category-select"]').click();
    await page.getByText(category.name, { exact: true }).first().click();
    // The amount goes in last and Enter submits from inside it, so the
    // field never blurs: the keypress itself has to commit the value.
    await fillAmount(page, '#amount', '99.99');
    await page.locator('#amount').press('Enter');
    await dontSee(page, 'Create Transaction');
    await expectPath(page, '/transactions');
    await see(page, 'Test Transaction Enter');

    // The type toggle defaults to Expense, so a typed 99.99 stores negative.
    expect(
        await count('transactions', { user_id: user.id, amount: -9999 }),
    ).toBeGreaterThan(0);
});

test('accepts negative amounts', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const category = await createCategory({ user_id: user.id });
    await createAccount({
        user_id: user.id,
        name: 'Test Checking',
        currency_code: 'USD',
        type: 'checking',
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await page.locator('[data-testid="add-transaction-button"]').click();
    await page.locator('#description').fill('Test Negative Amount');
    await fillAmount(page, '#amount', '-50.00');
    // The account, category and label fields open behind the reveal.
    await page.locator('[data-testid="toggle-more-options"]').click();
    await page.locator('[data-testid="account-select"]').click();
    await see(page, 'Test Checking');
    await page.locator('[role="option"]:has-text("Test Checking")').click();
    await page.locator('[data-testid="category-select"]').click();
    await page.getByText(category.name, { exact: true }).first().click();
    await page.locator('[data-testid="submit-transaction"]').click();
    await dontSee(page, 'Create Transaction');
    await expectPath(page, '/transactions');
    await see(page, 'Test Negative Amount');

    expect(
        await count('transactions', { user_id: user.id, amount: -5000 }),
    ).toBeGreaterThan(0);
});

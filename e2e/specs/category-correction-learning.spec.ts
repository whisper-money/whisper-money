import {
    count,
    createAccount,
    createBank,
    createCategory,
    createTransaction,
    createUser,
    expect,
    loginAs,
    see,
    test,
} from '../support';

test('learns a forward rule from an inline correction and lets the user undo it', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'Learn Bank' });
    const fuel = await createCategory({ user_id: user.id, name: 'Fuel' });
    const groceries = await createCategory({
        user_id: user.id,
        name: 'Groceries',
    });
    const account = await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Learn Account',
        currency_code: 'EUR',
        type: 'checking',
    });

    // A supermarket purchase the AI mislabeled as Fuel — the exact complaint.
    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: fuel.id,
        category_source: 'ai',
        ai_confidence: 0.9,
        creditor_name: 'Mercadona',
        description: 'Mercadona compra',
        amount: -4300,
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await see(page, 'Mercadona compra');
    await page.locator('[data-testid="row-category-select"]').click();
    await page.waitForTimeout(1000);
    await see(page, 'Groceries');
    await page.getByText('Groceries', { exact: true }).first().click();
    await see(page, 'similar transactions will be categorized automatically');

    const learned = {
        origin: 'correction',
        action_category_id: groceries.id,
        deleted_at: null,
    };
    expect(await count('automation_rules', learned)).toBe(1);

    // Undo removes the learned rule (the correction itself stays applied).
    await page.getByText('Undo', { exact: true }).first().click();

    // The undo is a request with no UI echo.
    await expect
        .poll(() =>
            count('automation_rules', {
                origin: 'correction',
                deleted_at: null,
            }),
        )
        .toBe(0);
});

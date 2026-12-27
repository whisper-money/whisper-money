import {
    attachLabel,
    createAccount,
    createCategory,
    createSavingsGoal,
    createTransaction,
    createUser,
    dontSee,
    expect,
    fresh,
    loginAs,
    now,
    row,
    rows,
    see,
    test,
} from '../support';

test('splits a transaction into two parts and merges it back', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    await createCategory({ user_id: user.id, name: 'Groceries' });
    const account = await createAccount({
        user_id: user.id,
        name: 'Split Account',
        currency_code: 'USD',
    });

    const original = await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: null,
        description: 'SUPERMARKET RUN',
        amount: -5000,
        transaction_date: now().toDateString(),
        currency_code: 'USD',
        source: 'enablebanking',
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    // The row opens the edit dialog, which carries the second way into a split.
    await see(page, 'SUPERMARKET RUN');
    await page.getByText('SUPERMARKET RUN', { exact: true }).first().click();
    await see(page, 'Edit Transaction');
    await page.locator('[data-testid="split-transaction"]').click();
    await see(page, 'Split transaction');
    await page.locator('#split-amount-0').fill('30');
    await page.locator('#split-amount-1').fill('20');
    await see(page, 'All shared out');
    await page.locator('[data-testid="submit-split"]').click();
    await dontSee(page, 'All shared out');
    // The table shows the parts as soon as the dialog closes.
    await see(page, '$30.00');
    await see(page, '$20.00');

    expect(
        (await rows('transactions', { split_parent_id: original.id }))
            .map((row) => row.amount)
            .sort((a, b) => a - b),
    ).toEqual([-3000, -2000]);
    expect((await fresh(original)).deleted_at).not.toBeNull();
});

test('splits from the row menu, the entry point people actually use', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    await createCategory({ user_id: user.id, name: 'Groceries' });
    const account = await createAccount({
        user_id: user.id,
        name: 'Menu Account',
        currency_code: 'USD',
    });

    const original = await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: null,
        description: 'CORNER SHOP',
        amount: -4000,
        transaction_date: now().toDateString(),
        currency_code: 'USD',
        source: 'enablebanking',
    });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'CORNER SHOP');
    await page.getByText('Open menu', { exact: true }).first().click();
    await see(page, 'Split');
    await page.getByText('Split', { exact: true }).first().click();
    await see(page, 'Split transaction');
    await page.locator('#split-amount-0').fill('25');
    await page.locator('#split-amount-1').fill('15');
    await see(page, 'All shared out');
    await page.locator('[data-testid="submit-split"]').click();
    await dontSee(page, 'All shared out');
    await see(page, '$25.00');
    await see(page, '$15.00');

    expect(
        (await rows('transactions', { split_parent_id: original.id }))
            .map((row) => row.amount)
            .sort((a, b) => a - b),
    ).toEqual([-2500, -1500]);
});

test('shows the parts on a savings goal page, and the original again once merged back', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    const account = await createAccount({
        user_id: user.id,
        type: 'checking',
        currency_code: 'USD',
    });
    const goal = await createSavingsGoal({ user_id: user.id, name: 'Trip' });

    const original = await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: null,
        description: 'TRAVEL AGENCY',
        amount: -4000,
        transaction_date: now().toDateString(),
        currency_code: 'USD',
        source: 'enablebanking',
    });
    await attachLabel(original, { id: goal.label_id });

    await loginAs(page, user);

    await page.goto(`/savings-goals/${goal.id}`);

    // Its rows are held in the page, so they come in again with its props.
    await see(page, 'TRAVEL AGENCY');
    await page.getByText('Open menu', { exact: true }).first().click();
    await see(page, 'Split');
    await page.getByText('Split', { exact: true }).first().click();
    await see(page, 'Split transaction');
    await page.locator('#split-amount-0').fill('25');
    await page.locator('#split-amount-1').fill('15');
    await see(page, 'All shared out');
    await page.locator('[data-testid="submit-split"]').click();
    await see(page, '$25.00');
    await see(page, '$15.00');
    await page.getByText('Open menu', { exact: true }).first().click();
    await see(page, 'Merge the split back');
    await page
        .getByText('Merge the split back', { exact: true })
        .first()
        .click();
    await see(page, 'Merge the 2 splits back?');
    await page.getByText('Merge', { exact: true }).first().click();
    await see(page, 'The split was merged back.');
    await dontSee(page, '$25.00');
    await dontSee(page, '$15.00');

    expect(await row('transactions', { id: original.id })).not.toBeNull();
});

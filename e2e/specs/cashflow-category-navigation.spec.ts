import {
    createAccount,
    createCategory,
    createTransaction,
    createUser,
    expectPath,
    expectQuery,
    loginAs,
    now,
    see,
    test,
} from '../support';

test('clicking an expense category on cashflow page navigates to transactions with filters', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    const account = await createAccount({ user_id: user.id });
    const category = await createCategory({
        user_id: user.id,
        type: 'expense',
        name: 'Groceries',
    });

    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: category.id,
        amount: -5000,
        transaction_date: now().startOfMonth(),
    });

    const period = now().toMonthString();

    await loginAs(page, user);

    await page.goto(`/cashflow?period=${period}`);

    await see(page, 'Groceries');
    await page.getByText('Groceries', { exact: true }).first().click();
    await expectPath(page, '/transactions');
    await expectQuery(page, 'category_ids', category.id);
});

test('clicking an income category on cashflow page navigates to transactions with filters', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    const account = await createAccount({ user_id: user.id });
    const category = await createCategory({
        user_id: user.id,
        type: 'income',
        name: 'Salary',
    });

    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: category.id,
        amount: 200000,
        transaction_date: now().startOfMonth(),
    });

    const period = now().toMonthString();

    await loginAs(page, user);

    await page.goto(`/cashflow?period=${period}`);

    await see(page, 'Salary');
    await page.getByText('Salary', { exact: true }).first().click();
    await expectPath(page, '/transactions');
    await expectQuery(page, 'category_ids', category.id);
});

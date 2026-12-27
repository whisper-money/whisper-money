import {
    childOf,
    containing,
    count,
    createCategory,
    createUser,
    dontSee,
    expect,
    loginAs,
    see,
    test,
} from '../support';

test('vertically centers category table cells', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    await createCategory({
        user_id: user.id,
        name: 'Investments',
        icon: 'ChartNoAxesColumnIncreasing',
        color: 'lime',
        type: 'transfer',
    });

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Investments');
    await expect(
        page.locator('tbody tr td[data-slot="table-cell"]:first-child'),
    ).toHaveAttribute('class', containing('align-middle'));
});

test('can create a new category', async ({ page }) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Categories, labels & rules');
    await page.getByText('Create Category', { exact: true }).first().click();
    await page.locator('[name="name"]').fill('Entertainment');
    await page.getByText('Select an icon', { exact: true }).first().click();
    await page.locator('//div[@role="option"][1]').click();
    await page.getByText('Select a color', { exact: true }).first().click();
    await page.locator('//div[@role="option"][contains(., "purple")]').click();
    await page.getByText('Select a type', { exact: true }).first().click();
    await page.locator('//div[@role="option"][contains(., "Expense")]').click();
    await see(page, 'Cashflow and charts');
    await see(
        page,
        'Expense categories count as cash outflow and appear in spending charts, including top spending categories',
    );
    await page.locator('button[type="submit"]').click();
    await dontSee(page, 'Add a new category to organize your transactions');
    await see(page, 'Entertainment');

    expect(
        await count('categories', {
            user_id: user.id,
            name: 'Entertainment',
            color: 'purple',
            type: 'expense',
            cashflow_direction: 'hidden',
        }),
    ).toBeGreaterThan(0);
});

for (const [type, expectedText] of [
    [
        'Savings',
        'Savings categories appear as saved money at the top of cashflow and as cash outflow in the cashflow chart',
    ],
    [
        'Investment',
        'Investment categories appear as invested money at the top of cashflow and as cash outflow in the cashflow chart',
    ],
]) {
    test(`explains savings and investment category cashflow impact in the create dialog (${type})`, async ({
        page,
    }) => {
        const user = await createUser({}, 'onboarded');

        await loginAs(page, user);

        await page.goto('/settings/categories');

        await see(page, 'Categories, labels & rules');
        await page
            .getByText('Create Category', { exact: true })
            .first()
            .click();
        await page.getByText('Select a type', { exact: true }).first().click();
        await page
            .locator(`//div[@role="option"][contains(., "${type}")]`)
            .click();
        await see(page, 'Cashflow and charts');
        await see(page, expectedText);
        await see(
            page,
            'stay out of income, expenses, and top spending categories',
        );
    });
}

test('shows locked income cashflow direction in the create dialog', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Categories, labels & rules');
    await page.getByText('Create Category', { exact: true }).first().click();
    await see(page, 'Cashflow and charts');
    await see(
        page,
        'Choose a category type to see how it affects cashflow and charts',
    );
    await page.getByText('Select a type', { exact: true }).first().click();
    await page.locator('//div[@role="option"][contains(., "Income")]').click();
    await see(
        page,
        'Income categories count as cash inflow and appear in income charts',
    );
    await see(page, 'They do not appear in top spending categories');
});

test('can create a new transfer category with a cashflow analytics direction', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Categories, labels & rules');
    await page.getByText('Create Category', { exact: true }).first().click();
    await page.locator('[name="name"]').fill('Emergency Fund');
    await page.getByText('Select an icon', { exact: true }).first().click();
    await page
        .locator('//div[@role="option"][contains(., "PiggyBank")]')
        .click();
    await page.getByText('Select a color', { exact: true }).first().click();
    await page.locator('//div[@role="option"][contains(., "lime")]').click();
    await page.getByText('Select a type', { exact: true }).first().click();
    await page
        .locator('//div[@role="option"][contains(., "Transfer")]')
        .click();
    await see(page, 'Cashflow and charts');
    await see(
        page,
        'Transfer categories are excluded from income, expenses, and top spending categories',
    );
    await see(page, 'Choose whether to show them in the cashflow chart');
    await page
        .getByText('Do not show in cashflow chart', { exact: true })
        .first()
        .click();
    await page
        .locator(
            '//div[@role="option"][contains(., "Show in cashflow chart as outflow")]',
        )
        .click();
    await page.getByText('Save', { exact: true }).first().click();
    await dontSee(page, 'Add a new category to organize your transactions');
    await see(page, 'Emergency Fund');

    expect(
        await count('categories', {
            user_id: user.id,
            name: 'Emergency Fund',
            color: 'lime',
            type: 'transfer',
            cashflow_direction: 'outflow',
        }),
    ).toBeGreaterThan(0);
});

test('can filter categories by name', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    await createCategory({ user_id: user.id, name: 'Groceries' });
    await createCategory({ user_id: user.id, name: 'Entertainment' });

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Categories, labels & rules');
    await see(page, 'Groceries');
    await page
        .locator('input[placeholder="Filter categories..."]')
        .fill('Groceries');
    await dontSee(page, 'Entertainment');
    await see(page, 'Groceries');
});

test('shows empty state when no categories exist', async ({ page }) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Categories, labels & rules');
    await see(page, 'No categories found');
});

test('can edit an existing category via context menu', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const category = await createCategory({
        user_id: user.id,
        name: 'Old Category',
        icon: 'Tag',
        color: 'blue',
    });

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Old Category');
    await page
        .getByText('Old Category', { exact: true })
        .first()
        .click({ button: 'right' });
    await page.getByText('Edit', { exact: true }).first().click();
    await see(page, 'Edit Category');
    await page.locator('[name="name"]').fill('Updated Category');
    await page.locator('//button[contains(., "Update")]').click();
    await dontSee(page, 'Edit Category');
    await see(page, 'Updated Category');

    expect(
        await count('categories', {
            id: category.id,
            name: 'Updated Category',
        }),
    ).toBeGreaterThan(0);
});

test('shows transfer type description when transfer type is selected in edit dialog', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    await createCategory({
        user_id: user.id,
        name: 'Test Category',
        icon: 'Tag',
        color: 'blue',
        type: 'expense',
    });

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Test Category');
    await page
        .getByText('Test Category', { exact: true })
        .first()
        .click({ button: 'right' });
    await page.getByText('Edit', { exact: true }).first().click();
    await see(page, 'Edit Category');
    await page.locator('//button[contains(., "Expense")]').click();
    await page
        .locator('//div[@role="option"][contains(., "Transfer")]')
        .click();
    await see(
        page,
        'Transfer categories are excluded from income, expenses, and top spending categories',
    );
    await see(page, 'Choose whether to show them in the cashflow chart');
});

test('can create a subcategory from a category row context menu', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    const parent = await createCategory({
        user_id: user.id,
        name: 'Food',
        icon: 'Utensils',
        color: 'green',
        type: 'expense',
    });

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Food');
    await page
        .getByText('Food', { exact: true })
        .first()
        .click({ button: 'right' });
    await page.getByText('Create subcategory', { exact: true }).first().click();
    await see(page, 'Add a new category to organize your transactions');
    await see(page, 'Inherited from parent');
    await page.locator('[name="name"]').fill('Groceries');
    await page.getByText('Select an icon', { exact: true }).first().click();
    await page
        .locator('//div[@role="option"][contains(., "ShoppingBasket")]')
        .click();
    await page.getByText('Save', { exact: true }).first().click();
    await dontSee(page, 'Add a new category to organize your transactions');
    await see(page, 'Groceries');

    expect(
        await count('categories', {
            user_id: user.id,
            name: 'Groceries',
            parent_id: parent.id,
            color: 'green',
            type: 'expense',
        }),
    ).toBeGreaterThan(0);
});

test('does not offer a subcategory on categories at the deepest level', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    const food = await createCategory({ user_id: user.id, name: 'Food' });
    const groceries = await createCategory(
        { name: 'Groceries' },
        childOf(food),
    );
    await createCategory({ name: 'Organic' }, childOf(groceries));

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await see(page, 'Organic');
    await page
        .getByText('Organic', { exact: true })
        .first()
        .click({ button: 'right' });
    await page.waitForTimeout(500);
    await see(page, 'Edit');
    await dontSee(page, 'Create subcategory');
});

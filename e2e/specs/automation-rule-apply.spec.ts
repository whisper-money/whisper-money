import {
    config,
    count,
    createAutomationRule,
    createCategory,
    dontSee,
    expect,
    fresh,
    loginAs,
    planning,
    type Row,
    row,
    rows,
    see,
    test,
} from '../support';

/**
 * What happens after a rule is saved: the prompt that offers to apply it to the
 * movements already in the account, the preview of what it would touch, the
 * apply itself, and deleting the rule afterwards.
 *
 * automation-rule-builder.spec.ts covers building the rule, and rust/tests the
 * endpoints behind it, including the queued path a match count above the sync threshold takes. This
 * file walks the one a user with a handful of matches actually sees.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });
});

test('offers to apply a newly saved rule and categorises the transactions it matches', async ({
    page,
}) => {
    const user = await planning.user();
    const account = await planning.account(user, 'Everyday Checking');
    const category = await createCategory({
        user_id: user.id,
        name: 'Groceries',
    });

    const matching = await Promise.all(
        ['Grocery store downtown', 'Grocery store airport'].map((description) =>
            planning.transaction(user, account, description, -4210),
        ),
    );
    const untouched = await planning.transaction(
        user,
        account,
        'Cinema tickets',
        -2500,
    );

    await loginAs(page, user);

    await page.goto('/settings/automation-rules');

    await see(page, 'Categories, labels & rules');
    await page.locator('button:has-text("Create Rule")').click();
    await see(page, 'Create Automation Rule');
    await page.locator('#title').fill('Groceries rule');
    await page.locator('input[placeholder="Value"]').fill('grocery');
    await page.locator('[data-testid="action-category-select"]').click();
    await page.getByText('Groceries', { exact: true }).first().click();
    await page.locator('[data-testid="submit-automation-rule"]').click();
    // Saving the rule flashes its id, which is what opens this prompt.
    await see(page, 'Apply this rule to your existing transactions?');
    await page.locator('button:has-text("Review matches")').click();
    await see(page, '2 matching transaction(s)');
    await see(page, 'Grocery store downtown');
    await see(page, 'Grocery store airport');
    await dontSee(page, 'Cinema tickets');
    await page.locator('button:has-text("Apply to 2 transaction(s)")').click();
    await see(page, 'Rule applied to 2 transaction(s).');

    const rule = await row('automation_rules', { user_id: user.id });

    expect(rule.title).toBe('Groceries rule');
    expect(rule.priority).toBe(0);
    expect(rule.action_category_id).toBe(category.id);

    expect(
        (
            await rows('transactions', {
                id: matching.map((row: Row) => row.id),
            })
        ).map((row) => row.category_id),
    ).toEqual([category.id, category.id]);
    expect((await fresh(untouched)).category_id).toBeNull();

    await page.goto('/transactions');
    await see(page, 'Grocery store downtown');
    await see(page, 'Groceries');
});

test('deletes an automation rule from the actions menu', async ({ page }) => {
    const user = await planning.user();
    const rule = await createAutomationRule({
        user_id: user.id,
        title: 'Groceries rule',
        rules_json: { in: ['grocery', { var: 'description' }] },
        action_category_id: null,
    });

    await loginAs(page, user);

    await page.goto('/settings/automation-rules');

    await see(page, 'Groceries rule');
    await page.locator('button[aria-label="Actions"]').click();
    await page.locator('[role="menuitem"]:has-text("Delete")').click();
    await see(page, 'Delete Automation Rule');
    await page
        .locator('[role="alertdialog"] button:has-text("Delete")')
        .click();
    await see(page, 'No automation rules found.');

    expect(
        await count('automation_rules', { id: rule.id, deleted_at: null }),
    ).toBe(0);
});

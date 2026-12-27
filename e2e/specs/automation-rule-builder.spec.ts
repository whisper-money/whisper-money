import {
    count,
    createCategoryViaUI,
    createUser,
    dontSee,
    expect,
    expectScript,
    fake,
    loginAs,
    type Page,
    row,
    see,
    test,
} from '../support';

test.beforeEach(async () => {
    await fake('notifications');
});

test('can select different field types and operators', async ({ page }) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await createCategoryViaUI(page, 'Bills');

    await page.goto('/settings/automation-rules');

    await see(page, 'Categories, labels & rules');
    await page.locator('button:has-text("Create Rule")').click();
    await page.locator('#title').fill('Amount Rule');
    await page.locator('button:has-text("Description")').click();
    await page.locator('[role="option"]:has-text("Amount")').click();
    // After selecting Amount, the value input becomes the masked AmountInput
    await page.locator('input[placeholder="Value"]').fill('-5');
    await page.locator('[data-testid="action-category-select"]').click();
    await page.getByText('Bills', { exact: true }).first().click();
    await page.locator('[data-testid="submit-automation-rule"]').click();
    await dontSee(page, 'Create Automation Rule');

    await page.goto('/settings/automation-rules');

    await see(page, 'Amount Rule');

    const rule = await row('automation_rules', { user_id: user.id });

    // AmountInput speaks cents, the rule stores currency units: -5, not -500.
    // `rules_json` is persisted as a JSON string, and `equals` is the default
    // operator for Amount since this test only changes the field.
    expect(rule.rules_json).toEqual({ '==': [{ var: 'amount' }, -5] });
});

test('can edit an existing rule with visual builder', async ({ page }) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await createCategoryViaUI(page, 'Transport');

    await page.goto('/settings/automation-rules');

    // First create a rule to edit
    await see(page, 'Categories, labels & rules');
    await page.locator('button:has-text("Create Rule")').click();
    await page.locator('#title').fill('Original Rule');
    await page.locator('input[placeholder="Value"]').fill('grocery');
    await page.locator('[data-testid="action-category-select"]').click();
    await page.getByText('Transport', { exact: true }).first().click();
    await page.locator('[data-testid="submit-automation-rule"]').click();
    await dontSee(page, 'Create Automation Rule');

    await page.goto('/settings/automation-rules');

    // Now edit it
    await see(page, 'Original Rule');
    await page.locator('button[aria-label="Actions"]').click();
    await page.getByText('Edit', { exact: true }).first().click();
    await see(page, 'Edit Automation Rule');
    await page.locator('#title').fill('Updated Rule');
    await page.locator('[data-testid="submit-automation-rule"]').click();
    await dontSee(page, 'Edit Automation Rule');

    await page.goto('/settings/automation-rules');

    await see(page, 'Updated Rule');
});

test('validates that at least one condition is required', async ({ page }) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await createCategoryViaUI(page, 'Entertainment');

    await page.goto('/settings/automation-rules');

    await see(page, 'Categories, labels & rules');
    await page.locator('button:has-text("Create Rule")').click();
    await page.locator('#title').fill('Invalid Rule');
    await page.locator('[data-testid="action-category-select"]').click();
    await page.getByText('Entertainment', { exact: true }).first().click();
    await page.locator('[data-testid="submit-automation-rule"]').click();
    await see(page, 'At least one valid condition is required');

    expect(
        await count('automation_rules', {
            user_id: user.id,
            title: 'Invalid Rule',
        }),
    ).toBe(0);
});

test('can use is empty operator for nullable fields', async ({ page }) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await createCategoryViaUI(page, 'Travel');

    await page.goto('/settings/automation-rules');

    await see(page, 'Categories, labels & rules');
    await page.locator('button:has-text("Create Rule")').click();
    await page.locator('#title').fill('Empty Creditor Rule');
    await page.locator('button:has-text("Description")').click();
    await page.locator('[role="option"]:has-text("Creditor Name")').click();
    // Click the operator dropdown - it shows "contains" by default for Creditor Name
    await page.locator('button[role="combobox"]:has-text("contains")').click();
    await page.locator('[role="option"]:has-text("is empty")').click();
    await page.locator('[data-testid="action-category-select"]').click();
    await page.getByText('Travel', { exact: true }).first().click();
    await page.locator('[data-testid="submit-automation-rule"]').click();
    await dontSee(page, 'Create Automation Rule');

    await page.goto('/settings/automation-rules');

    await see(page, 'Empty Creditor Rule');

    expect(
        await count('automation_rules', {
            user_id: user.id,
            title: 'Empty Creditor Rule',
        }),
    ).toBeGreaterThan(0);
});

// The exception the negative operators exist for. Reopening the rule is the half
// worth testing: it only comes back as "does not contain" if parseJsonLogic
// unwraps the `!` the builder wrote.
test('can build an exception rule and reopen it with the negative operator', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await createCategoryViaUI(page, 'Subscriptions');

    await page.goto('/settings/automation-rules');

    await see(page, 'Categories, labels & rules');
    await page.locator('button:has-text("Create Rule")').click();
    await page.locator('#title').fill('Exception Rule');
    await page.locator('input[placeholder="Value"]').fill('keyword');
    await page.getByText('Add Condition', { exact: true }).first().click();
    // A new group joins its conditions with OR; the exception needs AND.
    await page.locator('[data-testid="toggle-condition-operator"]').click();
    await see(page, 'AND');
    // The second condition, still on the "contains" default it was created with.
    await page
        .locator('button[role="combobox"]:has-text("contains") >> nth=1')
        .click();
    await page.locator('[role="option"]:has-text("does not contain")').click();
    await page.locator('input[placeholder="Value"] >> nth=1').fill('visa card');
    await page.locator('[data-testid="action-category-select"]').click();
    await page.getByText('Subscriptions', { exact: true }).first().click();
    await page.locator('[data-testid="submit-automation-rule"]').click();
    await dontSee(page, 'Create Automation Rule');

    const rule = await row('automation_rules', { user_id: user.id });

    expect(rule.rules_json).toEqual({
        and: [
            { in: ['keyword', { var: 'description' }] },
            { '!': { in: ['visa card', { var: 'description' }] } },
        ],
    });

    await page.goto('/settings/automation-rules');

    await see(page, 'Exception Rule');
    await page.locator('button[aria-label="Actions"]').click();
    await page.getByText('Edit', { exact: true }).first().click();
    await see(page, 'Edit Automation Rule');
    await see(page, 'does not contain');
});

/**
 * Opens the create dialog with a two-condition group: "first" then "second".
 */
async function openRuleWithTwoConditions(
    page: Page,
    title: string,
): Promise<void> {
    await page.locator('button:has-text("Create Rule")').click();
    await page.locator('#title').fill(title);
    await page.locator('input[placeholder="Value"]').fill('first');
    await page.getByText('Add Condition', { exact: true }).first().click();
    await page.locator('input[placeholder="Value"] >> nth=1').fill('second');
}

async function saveRuleWithCategory(
    page: Page,
    category: string,
): Promise<void> {
    await page.locator('[data-testid="action-category-select"]').click();
    await page.getByText(category, { exact: true }).first().click();
    await page.locator('[data-testid="submit-automation-rule"]').click();
    await dontSee(page, 'Create Automation Rule');
}

// Order never changes what a rule matches, so all it has to do is come back the
// way it was left: it travels in rules_json's array order.
test('can move a group up with its arrow and keeps the order', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await createCategoryViaUI(page, 'Groceries');

    await page.goto('/settings/automation-rules');

    await page.locator('button:has-text("Create Rule")').click();
    await page.locator('#title').fill('Ordered Groups Rule');
    await page.locator('input[placeholder="Value"]').fill('grocery');
    await page.getByText('Add Group', { exact: true }).first().click();
    await page.locator('input[placeholder="Value"] >> nth=1').fill('market');
    await expect(
        page.locator('button[aria-label="Move group 1 up"]'),
    ).toBeDisabled();
    await page.locator('button[aria-label="Move group 2 up"]').press('Enter');

    // The pressed ↑ is now disabled at the top, so keyboard focus moves to ↓
    // instead of falling back to the page.
    await expectScript(
        page,
        'document.activeElement.getAttribute("aria-label")',
        'Move group 1 down',
    );

    expect(
        await page.evaluate(
            'document.activeElement.getAttribute("aria-label")',
        ),
    ).toBe('Move group 1 down');

    await saveRuleWithCategory(page, 'Groceries');

    const rule = await row('automation_rules', { user_id: user.id });

    expect(rule.rules_json).toEqual({
        or: [
            { in: ['market', { var: 'description' }] },
            { in: ['grocery', { var: 'description' }] },
        ],
    });
});

test('can drag a condition with the keyboard without closing the dialog', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await createCategoryViaUI(page, 'Shopping');

    await page.goto('/settings/automation-rules');

    await openRuleWithTwoConditions(page, 'Dragged Rule');

    // Escape cancels a drag; it must not also close the dialog around it.
    await page
        .locator('button[aria-label="Drag to reorder"] >> nth=1')
        .press('Space');
    await page.waitForTimeout(300);
    await page
        .locator('button[aria-label="Drag to reorder"] >> nth=1')
        .press('Escape');
    await page.waitForTimeout(300);
    await see(page, 'Create Automation Rule');
    await page
        .locator('button[aria-label="Drag to reorder"] >> nth=1')
        .press('Space');
    await page.waitForTimeout(300);
    await page
        .locator('button[aria-label="Drag to reorder"] >> nth=1')
        .press('ArrowUp');
    await page.waitForTimeout(300);
    await page
        .locator('button[aria-label="Drag to reorder"] >> nth=1')
        .press('Space');

    await saveRuleWithCategory(page, 'Shopping');

    const rule = await row('automation_rules', { user_id: user.id });

    expect(rule.rules_json).toEqual({
        or: [
            { in: ['second', { var: 'description' }] },
            { in: ['first', { var: 'description' }] },
        ],
    });
});

test('moves conditions with labelled arrows on a phone', async ({ page }) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/settings/categories');

    await createCategoryViaUI(page, 'Bills');

    await page.goto('/settings/automation-rules');

    await page.setViewportSize({ width: 390, height: 844 });

    await openRuleWithTwoConditions(page, 'Phone Rule');

    // Phones swap the drag handle for arrows inside a box titled with its position.
    await page.getByText('Add Condition', { exact: true }).first().click();
    await page.locator('input[placeholder="Value"] >> nth=2').fill('third');
    await see(page, 'Condition 3');
    await expect(
        page.locator('button[aria-label="Move condition 1 up"]'),
    ).toBeDisabled();
    await page
        .locator('button[aria-label="Move condition 1 down"]')
        .press('Enter');

    // The condition is now the second one, and focus stays on its arrow so the
    // next Enter keeps moving it.
    await expectScript(
        page,
        'document.activeElement.getAttribute("aria-label")',
        'Move condition 2 down',
    );

    expect(
        await page.evaluate(
            'document.activeElement.getAttribute("aria-label")',
        ),
    ).toBe('Move condition 2 down');

    await saveRuleWithCategory(page, 'Bills');

    const rule = await row('automation_rules', { user_id: user.id });

    expect(rule.rules_json).toEqual({
        or: [
            { in: ['second', { var: 'description' }] },
            { in: ['first', { var: 'description' }] },
            { in: ['third', { var: 'description' }] },
        ],
    });
});

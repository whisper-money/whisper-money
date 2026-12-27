import {
    attachLabel,
    config,
    count,
    dontSee,
    expect,
    expectPath,
    expectScript,
    fillAmount,
    fresh,
    loginAs,
    now,
    planning,
    refresh,
    row,
    see,
    test,
    update,
} from '../support';

/**
 * The savings-goal lifecycle as a user walks it: created from the Planning
 * page, filled by linking transactions to it, retargeted, archived and finally
 * deleted.
 *
 * The HTTP side of each step is covered in rust/tests.
 * What only a browser proves is that the dialogs on /budgets and
 * /savings-goals/{id} reach those endpoints, and that the progress the user
 * reads afterwards is the one the server computed.
 */
test.beforeEach(async () => {
    // Goals are not what the subscription gate is about; gating has its own
    // coverage.
    await config({ 'subscriptions.enabled': false });
});

test('creates a savings goal from the planning page and opens it', async ({
    page,
}) => {
    const user = await planning.user();
    const targetDate = now().addYear().toDateString();

    await loginAs(page, user);

    await page.goto('/budgets');

    await see(page, 'Budgets');
    await page.getByText('Create', { exact: true }).first().click();
    await page.locator('[role="menuitem"]:has-text("Savings Goal")').click();
    await see(page, 'Create Savings Goal');
    await fillAmount(page, '#goal-target', '1000');
    await page.locator('#goal-target-date').fill(targetDate);
    await page.locator('#goal-name').fill('Trip to Japan');
    await page.locator('[role="dialog"] button[type="submit"]').click();
    // Then how it counts: with no savings account, the transactions tagged.
    await see(page, 'How do we count what you save?');
    await page
        .locator('[role="dialog"] button:has-text("Create goal")')
        .click();
    await see(page, 'Starts this month');
    await see(page, 'Trip to Japan');
    await see(page, '$1,000.00');

    const goal = await row('savings_goals', { user_id: user.id });

    expect(goal.name).toBe('Trip to Japan');
    expect(goal.target_amount).toBe(100000);
    expect(goal.target_date).toBe(targetDate);

    // The goal's own label is what transactions get tagged with later.
    expect((await row('labels', { id: goal.label_id })).name).toBe(
        'Trip to Japan',
    );

    await page.goto('/budgets');
    await see(page, 'Trip to Japan');
    await see(page, '0%');
});

// The amount is typed last and the button clicked once: it has to unlock while
// the field still has the focus, or the first click lands on a disabled button
// and only a second one submits.
test('creates a monthly goal with a single click right after typing the amount', async ({
    page,
}) => {
    const user = await planning.user();

    await loginAs(page, user);

    await page.goto('/budgets');

    await see(page, 'Budgets');
    await page.getByText('Create', { exact: true }).first().click();
    await page.locator('[role="menuitem"]:has-text("Savings Goal")').click();
    await see(page, 'Create Savings Goal');
    await page
        .locator('[role="dialog"] button:has-text("Monthly (recurring)")')
        .click();
    await page.locator('#goal-name').fill('Rainy day fund');
    await page.locator('#goal-monthly-target').click();
    await fillAmount(page, '#goal-monthly-target', '300');
    await expectScript(
        page,
        "document.activeElement.id === 'goal-monthly-target'",
    );
    await expectScript(
        page,
        '!document.querySelector(\'[role="dialog"] button[type="submit"]\').disabled',
    );
    await page.locator('[role="dialog"] button[type="submit"]').click();
    await see(page, 'Rainy day fund');

    const goal = await row('savings_goals', { user_id: user.id });

    expect(goal.name).toBe('Rainy day fund');
    expect(goal.monthly_target_amount).toBe(30000);
});

// The typo behind #963. A five-digit year is a date the field accepts happily,
// and before the fix it travelled on to be mangled into a plausible year and
// then rejected by the column, losing the goal the user had just filled in. The
// year cap added there is what turns it away, and it does so here in the
// browser: the form never submits and no goal is created.
test('refuses a savings goal whose target year was mistyped', async ({
    page,
}) => {
    const user = await planning.user();

    await loginAs(page, user);

    await page.goto('/budgets');

    await see(page, 'Budgets');
    await page.getByText('Create', { exact: true }).first().click();
    await page.locator('[role="menuitem"]:has-text("Savings Goal")').click();
    await see(page, 'Create Savings Goal');
    await fillAmount(page, '#goal-target', '1000');
    await page.locator('#goal-target-date').fill('20026-11-10');
    await page.locator('#goal-name').fill('Typo');
    await page.locator('[role="dialog"] button[type="submit"]').click();
    // The field itself reports the year as out of range, which is what
    // blocks the submit.
    await expectScript(
        page,
        "document.querySelector('#goal-target-date').validity.rangeOverflow === true",
    );
    // So the dialog is still sitting there with what was typed in it.
    await see(page, 'Create Savings Goal');
    await expect(page.locator('#goal-name')).toHaveValue('Typo');

    expect(await count('savings_goals', { user_id: user.id })).toBe(0);
});

test('links transactions to a goal and moves its progress', async ({
    page,
}) => {
    const user = await planning.user();
    const checking = await planning.account(user, 'Everyday Checking');
    const savings = await planning.account(
        user,
        'Rainy Day Savings',
        'savings',
    );

    const [goal, label] = await planning.savingsGoal(
        user,
        'Trip to Japan',
        100000,
    );

    // Money leaving a checking account is a contribution...
    await planning.transaction(
        user,
        checking,
        'Standing order to savings',
        -30000,
    );
    // ...and so is money arriving in a savings account, which is the sign rule
    // #871 fixed.
    await planning.transaction(
        user,
        savings,
        'Year end bonus put aside',
        20000,
    );
    await planning.transaction(user, checking, 'Weekly groceries', -4210);

    await loginAs(page, user);

    await page.goto(`/savings-goals/${goal.id}`);

    await see(page, 'Trip to Japan');
    await see(page, '$0.00');
    await page.locator('button:has-text("Link transactions")').click();
    await see(page, 'Standing order to savings');
    await see(page, 'Year end bonus put aside');
    await page
        .locator(
            '[role="dialog"] label:has-text("Standing order to savings") [role="checkbox"]',
        )
        .click();
    await page
        .locator(
            '[role="dialog"] label:has-text("Year end bonus put aside") [role="checkbox"]',
        )
        .click();
    await see(page, '2 selected');
    await page
        .locator('[role="dialog"] button:has-text("Save changes")')
        .click();
    // 300 out of the checking account plus 200 into the savings one.
    await see(page, '$500.00');
    await see(page, '50%');

    expect(await count('label_transaction', { label_id: label.id })).toBe(2);

    // Both contributions are listed on the goal, the untagged one is not.
    await see(page, 'Standing order to savings');
    await see(page, 'Year end bonus put aside');
    await dontSee(page, 'Weekly groceries');
});

test('edits the target and archives the goal, which moves it to the archived section', async ({
    page,
}) => {
    const user = await planning.user();
    const checking = await planning.account(user, 'Everyday Checking');

    const [goal, label] = await planning.savingsGoal(
        user,
        'New kitchen',
        100000,
    );
    await attachLabel(
        await planning.transaction(
            user,
            checking,
            'Kitchen fund top-up',
            -25000,
        ),
        label,
    );

    await loginAs(page, user);

    await page.goto(`/savings-goals/${goal.id}`);

    await see(page, 'New kitchen');
    await see(page, '25%');
    // Edit and Archive sit in the page header; only Delete is in the menu.
    await page.locator('button:text-is("Edit")').click();
    await see(page, 'Edit Savings Goal');
    // Focus first: an AmountInput rewrites itself with the amount it
    // already holds the moment it gains focus, which lands on top of a
    // value typed into a field that was not focused yet.
    await page.locator('#edit-goal-target').click();
    await fillAmount(page, '#edit-goal-target', '500');
    await expect(page.locator('#edit-goal-target')).toHaveValue('500');
    // Blur commits the amount; the name field above it takes the focus.
    await page.locator('#edit-goal-name').click();
    await page.locator('[role="dialog"] button[type="submit"]').click();
    await see(page, '50%');

    expect((await fresh(goal)).target_amount).toBe(50000);

    await page.locator('button:text-is("Archive")').click();
    await see(page, 'Archive savings goal');
    await see(
        page,
        'The amount saved is frozen at what it is today, whatever happens to those transactions afterwards.',
    );
    await page
        .locator('[role="alertdialog"] button:has-text("Archive goal")')
        .click();
    await see(page, 'Archived');
    // An archived goal is read-only: nothing more can be linked to it.
    await dontSee(page, 'Link transactions');

    await refresh(goal);

    expect(goal.archived_at).not.toBeNull();
    expect(goal.archived_saved_amount).toBe(25000);

    await page.goto('/budgets');
    await see(page, 'Budgets');
    // It is off the live list and folded into the archived section.
    await dontSee(page, 'New kitchen');
    await page.locator('button:has-text("Archived (1)")').click();
    await see(page, 'New kitchen');
});

test('deletes an archived goal from its page', async ({ page }) => {
    const user = await planning.user();

    const [goal, label] = await planning.savingsGoal(
        user,
        'Old laptop fund',
        80000,
    );
    await update(goal, { archived_at: now(), archived_saved_amount: 12000 });
    await update(label, { deleted_at: now() });

    await loginAs(page, user);

    await page.goto(`/savings-goals/${goal.id}`);

    await see(page, 'Old laptop fund');
    await see(page, 'Archived');
    await page.locator('[aria-label="More options"]').click();
    await page.locator('[role="menuitem"]:has-text("Delete goal")').click();
    await see(page, 'Delete Savings Goal');
    await page
        .locator('[role="alertdialog"] button:has-text("Delete")')
        .click();
    await expectPath(page, '/budgets');
    await see(page, 'Budgets');
    await dontSee(page, 'Old laptop fund');

    expect(
        await count('savings_goals', { id: goal.id, deleted_at: null }),
    ).toBe(0);
});

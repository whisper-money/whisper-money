import {
    attachLabel,
    config,
    count,
    createAutomationRule,
    dontSee,
    expect,
    expectScript,
    iPhone14Pro,
    labelsOf,
    loginAs,
    type Page,
    type Row,
    see,
    seedTransactionsPage,
    test,
    type TransactionsPage,
    update,
} from '../support';

let fixture: TransactionsPage;

/**
 * The bar that appears once rows are ticked on the transactions list: changing
 * the category, adding and removing labels, deleting, and running the
 * automation rules again over the selection.
 */
test.beforeEach(async ({ page }) => {
    // Bypass the Stripe-backed subscription gate; gating itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    fixture = await seedTransactionsPage();

    await loginAs(page, fixture.user);
});

/**
 * A rule that moves anything bought at the supermarket to Utilities — a
 * category none of the seeded rows carry, so nothing else could have set it.
 */
async function seedGroceriesRule(fixture: Row): Promise<Row> {
    return await createAutomationRule({
        user_id: fixture.user.id,
        priority: 1,
        rules_json: { in: ['groceries', { var: 'description' }] },
        action_category_id: fixture.utilities.id,
    });
}

test('changes the category of every selected row', async ({ page }) => {
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await page
        .locator(
            'tr:has-text("Weekly groceries market") [aria-label="Select row"]',
        )
        .click();
    await page
        .locator('tr:has-text("Coffee subscription") [aria-label="Select row"]')
        .click();
    await expect(
        page.locator('[data-testid="bulk-selected-count"]').getByText('2'),
    ).toBeVisible();
    await page.locator('[data-testid="bulk-category-trigger"]').click();
    await page.locator('[cmdk-item]:has-text("Utilities")').click();
    await see(page, 'Updated 2 transactions');

    // The rows re-render with the new category, without reloading the list.
    await expect(
        page
            .locator('tr:has-text("Weekly groceries market")')
            .getByText('Utilities'),
    ).toBeVisible();
    await expect(
        page
            .locator('tr:has-text("Coffee subscription")')
            .getByText('Utilities'),
    ).toBeVisible();

    expect(
        (await fixture.movementNamed('Weekly groceries market')).category_id,
    ).toBe(fixture.utilities.id);
    expect(
        (await fixture.movementNamed('Coffee subscription')).category_id,
    ).toBe(fixture.utilities.id);
    expect(
        (await fixture.movementNamed('Monthly train pass')).category_id,
    ).toBe(fixture.transport.id);
});

test('extends the selection to every row matching the filters', async ({
    page,
}) => {
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await page
        .locator(
            'tr:has-text("Weekly groceries market") [aria-label="Select row"]',
        )
        .click();
    await expect(
        page.locator('[data-testid="bulk-selected-count"]').getByText('1'),
    ).toBeVisible();
    await page.locator('[data-testid="bulk-select-all"]').click();
    await see(page, 'All matching filters');
    await page.locator('[data-testid="bulk-category-trigger"]').click();
    await page.locator('[cmdk-item]:has-text("Utilities")').click();
    await see(page, 'Updated 8 transactions');

    expect(
        await count('transactions', {
            user_id: fixture.user.id,
            category_id: fixture.utilities.id,
        }),
    ).toBe(8);
});

test('categorizes every uncategorized row and empties the filtered list', async ({
    page,
}) => {
    // The gym fee falls outside the dates below, so it must stay as it is.
    for (const description of [
        'Coffee subscription',
        'Monthly train pass',
        'Gym membership fee',
    ]) {
        await update(await fixture.movementNamed(description), {
            category_id: null,
        });
    }
    const utilities = {
        user_id: fixture.user.id,
        category_id: fixture.utilities.id,
    };
    const alreadyThere = await count('transactions', utilities);

    await page.goto(
        '/transactions?category_ids=uncategorized&date_from=2026-04-01&date_to=2026-05-31',
    );

    await see(page, 'Coffee subscription');
    await dontSee(page, 'Weekly groceries market');
    await page
        .locator('tr:has-text("Coffee subscription") [aria-label="Select row"]')
        .click();
    await page.locator('[data-testid="bulk-select-all"]').click();
    await see(page, 'All matching filters');
    await page.locator('[data-testid="bulk-category-trigger"]').click();
    await page.locator('[cmdk-item]:has-text("Utilities")').click();
    await see(page, 'Updated 2 transactions');

    await dontSee(page, 'Coffee subscription');
    await dontSee(page, 'Monthly train pass');
    expect(await count('transactions', utilities)).toBe(alreadyThere + 2);
    expect(
        (await fixture.movementNamed('Gym membership fee')).category_id,
    ).toBeNull();
});

test('adds a label to the selection and clears it from the rows without a reload', async ({
    page,
}) => {
    await attachLabel(
        await fixture.movementNamed('Coffee subscription'),
        fixture.commute,
    );
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await page
        .locator(
            'tr:has-text("Weekly groceries market") [aria-label="Select row"]',
        )
        .click();
    await page
        .locator('tr:has-text("Coffee subscription") [aria-label="Select row"]')
        .click();
    await page.locator('[data-testid="bulk-labels-trigger"]').click();
    await page
        .locator('[data-testid="label-option"][data-label-name="Holiday"]')
        .click();
    await see(page, 'Updated 2 transactions');

    await expect(
        page
            .locator('tr:has-text("Weekly groceries market")')
            .getByText('Holiday'),
    ).toBeVisible();
    await expect(
        page.locator('tr:has-text("Coffee subscription")').getByText('Holiday'),
    ).toBeVisible();
    await expect(
        page.locator('tr:has-text("Coffee subscription")').getByText('Commute'),
    ).toBeVisible();

    expect(
        await labelsOf(await fixture.movementNamed('Weekly groceries market')),
    ).toHaveLength(1);
    expect(
        await labelsOf(await fixture.movementNamed('Coffee subscription')),
    ).toHaveLength(2);

    // A successful bulk change clears the selection, so removing the label
    // starts by ticking the same two rows again.
    await page
        .locator(
            'tr:has-text("Weekly groceries market") [aria-label="Select row"]',
        )
        .click();
    await page
        .locator('tr:has-text("Coffee subscription") [aria-label="Select row"]')
        .click();
    await page.locator('[data-testid="bulk-labels-trigger"]').click();
    await page.locator('[cmdk-item]:has-text("Remove all labels")').click();
    await see(page, 'Updated 2 transactions');

    // PHP-LARAVEL-952: the badges used to survive on screen until a reload.
    await expect(
        page
            .locator('tr:has-text("Weekly groceries market")')
            .getByText('Holiday'),
    ).toHaveCount(0);
    await expect(
        page.locator('tr:has-text("Coffee subscription")').getByText('Holiday'),
    ).toHaveCount(0);

    expect(
        await labelsOf(await fixture.movementNamed('Weekly groceries market')),
    ).toHaveLength(0);
    expect(
        await labelsOf(await fixture.movementNamed('Coffee subscription')),
    ).toHaveLength(0);
    expect(
        await labelsOf(await fixture.movementNamed('Hotel in Lisbon')),
    ).toHaveLength(1);
});

test('writes one note on the selection, replacing theirs, and removes it again without a reload', async ({
    page,
}) => {
    await update(await fixture.movementNamed('Weekly groceries market'), {
        notes: 'Old note',
    });

    // Notes are an optional column on the desktop table, hidden by default.
    await page.goto('/transactions');
    await page.evaluate(
        "localStorage.setItem('transactions-column-visibility', JSON.stringify({ notes: true }))",
    );

    await page.goto('/transactions');
    await see(page, 'Old note');
    await page
        .locator(
            'tr:has-text("Weekly groceries market") [aria-label="Select row"]',
        )
        .click();
    await page
        .locator('tr:has-text("Coffee subscription") [aria-label="Select row"]')
        .click();
    await page.locator('[data-testid="bulk-note-trigger"]').click();
    await page
        .locator('[data-testid="bulk-note-form"] textarea')
        .fill('Shared with Ana');
    await page
        .locator('[data-testid="bulk-note-form"] button[type="submit"]')
        .click();
    await see(page, 'Updated 2 transactions');

    // The note replaces the old one on screen, without reloading the list.
    await expect(
        page
            .locator('tr:has-text("Weekly groceries market")')
            .getByText('Shared with Ana'),
    ).toBeVisible();
    await dontSee(page, 'Old note');
    await expect(
        page
            .locator('tr:has-text("Coffee subscription")')
            .getByText('Shared with Ana'),
    ).toBeVisible();

    expect((await fixture.movementNamed('Weekly groceries market')).notes).toBe(
        'Shared with Ana',
    );
    expect((await fixture.movementNamed('Coffee subscription')).notes).toBe(
        'Shared with Ana',
    );
    expect(
        (await fixture.movementNamed('Monthly train pass')).notes,
    ).toBeNull();

    // Applied empty, it removes the notes.
    await page
        .locator(
            'tr:has-text("Weekly groceries market") [aria-label="Select row"]',
        )
        .click();
    await page
        .locator('tr:has-text("Coffee subscription") [aria-label="Select row"]')
        .click();
    await page.locator('[data-testid="bulk-note-trigger"]').click();
    await page
        .locator('[data-testid="bulk-note-form"] button[type="submit"]')
        .click();
    await see(page, 'Updated 2 transactions');
    await dontSee(page, 'Shared with Ana');

    expect(
        (await fixture.movementNamed('Weekly groceries market')).notes,
    ).toBeNull();
    expect(
        (await fixture.movementNamed('Coffee subscription')).notes,
    ).toBeNull();
});

test('deletes the selected rows through the confirmation dialog', async ({
    page,
}) => {
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await page
        .locator(
            'tr:has-text("Weekly groceries market") [aria-label="Select row"]',
        )
        .click();
    await page
        .locator('tr:has-text("Coffee subscription") [aria-label="Select row"]')
        .click();
    await page
        .locator('[data-test="bulk-actions-bar"] button:has-text("Delete")')
        .click();
    await see(page, 'Delete Transactions');
    // The dialog asks for the sentence back before it will delete anything.
    await page
        .locator('input[placeholder="Delete 2 Transactions"]')
        .fill('Delete 2 Transactions');
    await page.locator('[role="dialog"] button:has-text("Delete")').click();
    await dontSee(page, 'Weekly groceries market');
    await dontSee(page, 'Coffee subscription');
    await see(page, 'Monthly train pass');

    expect(
        await count('transactions', {
            user_id: fixture.user.id,
            description: ['Weekly groceries market', 'Coffee subscription'],
            deleted_at: null,
        }),
    ).toBe(0);
});

test('runs the automation rules again over the selection', async ({ page }) => {
    await seedGroceriesRule(fixture);

    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await page
        .locator(
            'tr:has-text("Weekly groceries market") [aria-label="Select row"]',
        )
        .click();
    await page
        .locator('tr:has-text("Monthly train pass") [aria-label="Select row"]')
        .click();
    await page
        .locator(
            '[data-test="bulk-actions-bar"] button:has-text("Apply rules")',
        )
        .click();
    await see(page, 'Rules applied');
    await expect(
        page
            .locator('tr:has-text("Weekly groceries market")')
            .getByText('Utilities'),
    ).toBeVisible();

    expect(
        (await fixture.movementNamed('Weekly groceries market')).category_id,
    ).toBe(fixture.utilities.id);
    expect(
        (await fixture.movementNamed('Monthly train pass')).category_id,
    ).toBe(fixture.transport.id);
});

test('drives the selection from the keyboard', async ({ page }) => {
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await page
        .locator(
            'tr:has-text("Weekly groceries market") [aria-label="Select row"]',
        )
        .click();
    await page
        .locator('tr:has-text("Coffee subscription") [aria-label="Select row"]')
        .click();
    await page
        .locator('tr:has-text("Coffee subscription") [aria-label="Select row"]')
        .press('c');
    await page.locator('[cmdk-item]:has-text("Utilities")').click();
    await see(page, 'Updated 2 transactions');

    expect(
        (await fixture.movementNamed('Coffee subscription')).category_id,
    ).toBe(fixture.utilities.id);

    // Backspace opens the confirmation, it never deletes on its own; Escape
    // closes the dialog first and only then clears the selection.
    const trainPass =
        'tr:has-text("Monthly train pass") [aria-label="Select row"]';

    await page.locator(trainPass).click();
    await page.locator(trainPass).press('Backspace');
    await see(page, 'Delete Transactions');
    await page.locator('[role="dialog"]').press('Escape');
    await dontSee(page, 'Delete Transactions');
    await expect(page.locator('[data-test="bulk-actions-bar"]')).toBeAttached();
    await page.locator(trainPass).press('Escape');
    await expect(page.locator('[data-test="bulk-actions-bar"]')).toBeHidden();

    expect(
        (await fixture.movementNamed('Monthly train pass')).deleted_at,
    ).toBeNull();
});

test('runs the automation rules again for a single row from its actions menu', async ({
    page,
}) => {
    await seedGroceriesRule(fixture);

    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await page
        .locator(
            'tr:has-text("Weekly groceries market") button:has-text("Open menu")',
        )
        .click();
    await page.locator('[role="menuitem"]:has-text("Apply rules")').click();
    await expect(
        page
            .locator('tr:has-text("Weekly groceries market")')
            .getByText('Utilities'),
    ).toBeVisible();

    expect(
        (await fixture.movementNamed('Weekly groceries market')).category_id,
    ).toBe(fixture.utilities.id);
});

/**
 * On the phone the list is drawn as a compact list. Once a row is ticked (from
 * its category circle or a long press) taps toggle rows, and the compact bar takes
 * over until the selection is empty again.
 */
async function visitTransactionsOnAPhone(page: Page) {
    await page.goto('/transactions');
}

/**
 * Waits out the phone drawer's half-second slide in. A tap aimed at one of its
 * items while it is still moving can land on the overlay instead, which closes
 * the drawer and lets the click fall through to whatever row is underneath.
 */
async function waitForDrawerToSettle(page: Page): Promise<void> {
    await page.evaluate(`    Promise.allSettled(
        document.getAnimations()
            .filter((animation) => animation.effect?.target?.closest?.('[data-vaul-drawer], [data-vaul-overlay]'))
            .map((animation) => animation.finished),
    )`);
}

test.describe(() => {
    test.use(iPhone14Pro);

    test('selects a row from its category circle and then by tapping rows on a phone', async ({
        page,
    }) => {
        await visitTransactionsOnAPhone(page);

        await see(page, 'Weekly groceries market');
        await expect(
            page.locator('[data-test="mobile-bulk-actions-bar"]'),
        ).toBeHidden();
        await expect(page.locator('[aria-label="Select row"]')).toBeHidden();
        await page
            .locator('[aria-label="Select Weekly groceries market"]')
            .click();
        await expect(
            page
                .locator('[data-testid="bulk-selected-count"]')
                .getByText('1 transaction'),
        ).toBeVisible();
        // The bar takes the bottom nav's place rather than sitting over it.
        await expect(page.locator('[data-test="mobile-nav"]')).toBeHidden();
        await page
            .locator(
                '[data-testid="transaction-list-row"]:has-text("Coffee subscription")',
            )
            .click();
        await expect(
            page
                .locator('[data-testid="bulk-selected-count"]')
                .getByText('2 transactions'),
        ).toBeVisible();
        // A tap toggles the row; it does not open the edit dialog.
        await dontSee(page, 'Edit Transaction');
        await page.locator('[data-testid="bulk-category-trigger"]').click();
        await see(page, 'Change category');

        await waitForDrawerToSettle(page);

        await page
            .locator('[data-vaul-drawer] [cmdk-item]:has-text("Utilities")')
            .click();
        await see(page, 'Updated 2 transactions');
        // A bulk change that went through empties the selection.
        await expect(
            page.locator('[data-test="mobile-bulk-actions-bar"]'),
        ).toBeHidden();
        await expect(page.locator('[data-test="mobile-nav"]')).toBeVisible();

        expect(
            (await fixture.movementNamed('Weekly groceries market'))
                .category_id,
        ).toBe(fixture.utilities.id);
        expect(
            (await fixture.movementNamed('Monthly train pass')).category_id,
        ).toBe(fixture.transport.id);
    });
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('ticks a row on a long press and clears the selection from the menu on a phone', async ({
        page,
    }) => {
        await visitTransactionsOnAPhone(page);

        await see(page, 'Weekly groceries market');

        await page.evaluate(`    (async () => {
        const row = [...document.querySelectorAll('[data-testid="transaction-list-row"]')]
            .find((row) => row.textContent.includes('Weekly groceries market'));
        const { x, y } = row.getBoundingClientRect();
        const init = { bubbles: true, pointerType: 'touch', clientX: x + 20, clientY: y + 10 };
        row.dispatchEvent(new PointerEvent('pointerdown', init));
        await new Promise((resolve) => setTimeout(resolve, 600));
        row.dispatchEvent(new PointerEvent('pointerup', init));
    })()`);

        await expect(
            page
                .locator('[data-testid="bulk-selected-count"]')
                .getByText('1 transaction'),
        ).toBeVisible();
        await page.locator('[data-testid="bulk-more-actions"]').click();
        await see(page, 'Delete 1');
        await page
            .locator('[role="menuitem"]:has-text("Select all visible")')
            .click();
        await expect(
            page
                .locator('[data-testid="bulk-selected-count"]')
                .getByText('8 transactions'),
        ).toBeVisible();
        // Radix keeps the menu mounted through its exit animation. Pressing ⋯
        // before it is gone reopens the menu, and the leaving menu's
        // outside-press handler then closes it again.
        await expect(page.locator('[role="menu"]')).toHaveCount(0);
        await page.locator('[data-testid="bulk-more-actions"]').click();
        await page
            .locator('[role="menuitem"]:has-text("Clear selection")')
            .click();
        await expect(
            page.locator('[data-test="mobile-bulk-actions-bar"]'),
        ).toBeHidden();
    });
});

test('shrinks the bar to icons on one row when the content column is narrow', async ({
    page,
}) => {
    await page.setViewportSize({ width: 900, height: 800 });
    await page.goto('/transactions');

    // Beside the sidebar there is no room for the table, so it is the compact list.
    await see(page, 'Weekly groceries market');
    await expect(
        page.locator(
            '[data-testid="transaction-list-layout"][data-layout="list"]',
        ),
    ).toBeAttached();
    await page.locator('[aria-label="Select Weekly groceries market"]').click();
    await expect(
        page.locator('[data-test="bulk-actions-bar"][data-compact]'),
    ).toBeAttached();
    await expect(
        page.locator('[data-testid="bulk-selected-count"]').getByText('1'),
    ).toBeVisible();
    await expect(page.locator('[data-testid="bulk-select-all"]')).toBeVisible();
    await expect(page.locator('[aria-label="Apply rules"]')).toBeVisible();
    await expect(page.locator('[aria-label="Delete"]')).toBeVisible();
    await expect(page.locator('[aria-label="Clear selection"]')).toBeVisible();
    // One row, and inside the viewport rather than spilling off its edge.
    await expectScript(
        page,
        `    (() => {
        const bar = document.querySelector('[data-test="bulk-actions-bar"]').getBoundingClientRect();

        return bar.height < 60 && bar.left >= 0 && bar.right <= window.innerWidth;
    })()`,
    );
    await page.locator('[data-testid="bulk-labels-trigger"]').click();
    await expect(page.locator('[cmdk-input]')).toBeAttached();

    await page.setViewportSize({ width: 1600, height: 900 });
    await expect(
        page.locator('[data-test="bulk-actions-bar"][data-compact]'),
    ).toBeHidden();
    await expect(
        page.locator('[data-test="bulk-actions-bar"]').getByText('Apply rules'),
    ).toBeVisible();
});

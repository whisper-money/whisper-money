import {
    clickLoadMore,
    config,
    count,
    dontSee,
    expect,
    expectQuery,
    expectScript,
    fresh,
    iPhone14Pro,
    loginAs,
    type Page,
    PAGE_SIZE,
    row,
    see,
    seedTransactionsPage,
    test,
    type TransactionsPage,
} from '../support';

let fixture: TransactionsPage;

/**
 * The transactions list beyond CRUD: the filters toolbar and its chips, the
 * saved views built on top of them, the page's header actions, paging, the
 * order of the rows, the summary of a filtered set and the analysis drawer.
 * Creating a transaction lives in amount-input.spec.ts; editing and deleting one
 * in transactions.spec.ts.
 *
 * Every popover here is a layer of its own that covers the toolbar under it,
 * so the tests close one (by clicking the page's title) and wait for it to be
 * gone before reaching for what it was hiding.
 */
test.beforeEach(async ({ page }) => {
    // Bypass the Stripe-backed subscription gate; gating itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    fixture = await seedTransactionsPage();

    await loginAs(page, fixture.user);
});

/**
 * Pick a facet from "+ Filter", which swaps the menu for that facet's editor
 * in the same popover.
 */
async function addTransactionFilter(page: Page, facet: string) {
    await page.locator('[data-testid="add-filter-button"]').click();
    await page
        .locator(
            `[data-testid="add-filter-popover"] [role="menuitem"]:text-is("${facet}")`,
        )
        .click();
}

/** Close whichever filter popover is open by clicking the page's title. */
async function closeFilterPopover(page: Page) {
    await page.locator('h1:has-text("Transactions")').click();
    await expect(page.locator('[data-slot="popover-content"]')).toHaveCount(0);
}

test('steps through the period and picks a custom range', async ({ page }) => {
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await see(page, 'Hotel in Lisbon');
    await expect(
        page.locator('[data-testid="period-stepper"]').getByText('All dates'),
    ).toBeVisible();

    // Each date lands its own visit, so the second one waits for the first to
    // come back before typing: the list is re-read from the server every time.
    await page.locator('[data-testid="period-stepper-label"]').click();
    await page.locator('[data-testid="filter-date-from"]').fill('2026-05-01');
    await expectQuery(page, 'date_from', '2026-05-01');
    await page.locator('[data-testid="filter-date-to"]').fill('2026-05-31');
    await expectQuery(page, 'date_to', '2026-05-31');

    // Only May survives: April and March are out.
    await closeFilterPopover(page);
    await expect(
        page.locator('[data-testid="period-stepper"]').getByText('May 2026'),
    ).toBeVisible();
    await see(page, 'Weekly groceries market');
    await see(page, 'Salary payment May');
    await dontSee(page, 'Hotel in Lisbon');
    await dontSee(page, 'Gym membership fee');

    // A whole month steps to the month before.
    await page.locator('[aria-label="Previous period"]').click();
    await expectQuery(page, 'date_from', '2026-04-01');
    await expectQuery(page, 'date_to', '2026-04-30');
    await expect(
        page.locator('[data-testid="period-stepper"]').getByText('April 2026'),
    ).toBeVisible();
    await see(page, 'Hotel in Lisbon');
    await dontSee(page, 'Weekly groceries market');

    // "All dates" takes the date filter off again.
    await page.locator('[data-testid="period-stepper-label"]').click();
    await page
        .locator('[data-testid="period-popover"] button:has-text("All dates")')
        .click();
    await expectQuery(page, 'date_from', null);
    await see(page, 'Weekly groceries market');
    await see(page, 'Gym membership fee');
});

test('narrows the list by account, category, label and type with chips', async ({
    page,
}) => {
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await expect(page.locator('[data-testid="filter-chips"]')).toBeHidden();

    // One account.
    await addTransactionFilter(page, 'Account');
    await page.locator('[cmdk-item]:has-text("Rainy Day Savings")').click();
    await see(page, 'Electricity bill May');
    await dontSee(page, 'Weekly groceries market');

    // That account AND one of its categories: the two filters intersect.
    await closeFilterPopover(page);
    await addTransactionFilter(page, 'Category');
    await page.locator('[cmdk-item]:has-text("Transport")').click();
    await see(page, 'Hotel in Lisbon');
    await see(page, 'Taxi to the airport');
    await dontSee(page, 'Electricity bill May');

    await closeFilterPopover(page);
    await expect(
        page
            .locator('[data-testid="filter-chip-account"]')
            .getByText('Rainy Day Savings'),
    ).toBeVisible();
    await expect(
        page
            .locator('[data-testid="filter-chip-category"]')
            .getByText('Transport'),
    ).toBeVisible();

    // The chip reopens its editor: swapping the category there. Unticking the
    // last one would take the filter, and its chip, off.
    await page
        .locator(
            '[data-testid="filter-chip-category"] button:has-text("Transport")',
        )
        .click();
    await page.locator('[cmdk-item]:has-text("Utilities")').click();
    await page.locator('[cmdk-item]:has-text("Transport")').click();
    await see(page, 'Electricity bill May');
    await dontSee(page, 'Hotel in Lisbon');

    // Its × takes the account off alone.
    await closeFilterPopover(page);
    await page.locator('[aria-label="Remove the Account filter"]').click();
    await expect(
        page.locator('[data-testid="filter-chip-account"]'),
    ).toBeHidden();
    await see(page, 'Gym membership fee');
    await dontSee(page, 'Weekly groceries market');

    // "Clear all" drops every chip.
    await page.locator('button:has-text("Clear all")').click();
    await expect(page.locator('[data-testid="filter-chips"]')).toBeHidden();
    await see(page, 'Weekly groceries market');

    // Income only, by type.
    await addTransactionFilter(page, 'Type');
    await page
        .locator('[data-testid="add-filter-popover"] button:has-text("Income")')
        .click();
    await see(page, 'Salary payment May');
    await dontSee(page, 'Weekly groceries market');

    await closeFilterPopover(page);
    await expect(
        page.locator('[data-testid="filter-chip-type"]').getByText('Income'),
    ).toBeVisible();
    await page.locator('button:has-text("Clear all")').click();

    // A label.
    await addTransactionFilter(page, 'Label');
    await page.locator('[cmdk-item]:has-text("Commute")').click();
    await see(page, 'Monthly train pass');
    await dontSee(page, 'Hotel in Lisbon');
});

test('narrows the list to the picked category types, leaving uncategorized rows out', async ({
    page,
}) => {
    await page.goto('/transactions');

    await addTransactionFilter(page, 'Category type');
    await page.locator('[cmdk-item]:has-text("Income")').click();
    await expectQuery(page, 'category_types', 'income');
    await see(page, 'Salary payment May');
    await dontSee(page, 'Weekly groceries market');

    // A second type widens it: every expense joins the income.
    await page.locator('[cmdk-item]:has-text("Expense")').click();
    await see(page, 'Weekly groceries market');
    await see(page, 'Salary payment May');

    await closeFilterPopover(page);
    await expect(
        page
            .locator('[data-testid="filter-chip-categoryType"]')
            .getByText('Income, Expense'),
    ).toBeVisible();
    await page
        .locator('[aria-label="Remove the Category type filter"]')
        .click();
    await expect(page.locator('[data-testid="filter-chips"]')).toBeHidden();
});

test('combines the search box with a filter, "/" putting the cursor in it', async ({
    page,
}) => {
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await page.locator('[data-testid="add-filter-button"]').press('/');
    await expectScript(
        page,
        'document.activeElement.dataset.testid',
        'transaction-search',
    );

    // Two movements from two different accounts carry May in their description.
    await page.locator('[data-testid="transaction-search"]').fill('May');
    await see(page, 'Electricity bill May');
    await see(page, 'Salary payment May');
    await dontSee(page, 'Weekly groceries market');

    // Narrowing to one account leaves a single row out of the two.
    await addTransactionFilter(page, 'Account');
    await page.locator('[cmdk-item]:has-text("Rainy Day Savings")').click();
    await see(page, 'Electricity bill May');
    await dontSee(page, 'Salary payment May');
});

test('saves the current filters as a view, applies it after a reload, updates and deletes it', async ({
    page,
}) => {
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');

    await addTransactionFilter(page, 'Label');
    await page.locator('[cmdk-item]:has-text("Holiday")').click();
    await see(page, 'Hotel in Lisbon');
    await dontSee(page, 'Weekly groceries market');

    await closeFilterPopover(page);
    await page.locator('button:has-text("Save as view")').click();
    await see(page, 'Give this set of filters a name');
    await page
        .locator('input[placeholder="e.g. Japan trip, Utilities"]')
        .fill('Holiday spending');
    await page.locator('[role="dialog"] button:has-text("Save")').click();
    await see(page, 'Filter saved');

    const savedFilter = await row('saved_filters', {
        user_id: fixture.user.id,
    });

    expect(savedFilter.name).toBe('Holiday spending');
    expect(savedFilter.filters.label_ids).toEqual([fixture.holiday.id]);

    // A fresh visit starts unfiltered, and the saved view narrows it again.
    await page.goto('/transactions');
    await see(page, 'Weekly groceries market');
    await page.locator('button:has-text("Saved views")').click();
    await page
        .locator('[role="menuitem"]:has-text("Holiday spending")')
        .click();
    await expect(page.locator('[role="menuitem"]')).toHaveCount(0);
    await see(page, 'Hotel in Lisbon');
    await dontSee(page, 'Weekly groceries market');

    // Changing the filters marks the saved one dirty and offers to update it.
    await page
        .locator('[data-testid="filter-chip-label"] button:has-text("Holiday")')
        .click();
    await page.locator('[cmdk-item]:has-text("Commute")').click();
    await see(page, 'Monthly train pass');

    await closeFilterPopover(page);
    await page.locator('[aria-label="Saved filters"]').click();
    await page.locator('[role="menuitem"]:has-text("Update")').click();
    await see(page, 'Filter updated');

    expect((await fresh(savedFilter)).filters.label_ids).toHaveLength(2);
    expect((await fresh(savedFilter)).filters.label_ids).toContain(
        fixture.commute.id,
    );

    await page.locator('[aria-label="Delete saved filter"]').click();
    await see(page, 'This action cannot be undone');
    await page.locator('button:has-text("Delete")').click();

    await expect
        .poll(
            async () =>
                await count('saved_filters', { user_id: fixture.user.id }),
        )
        .toBe(0);
});

test('keeps the page actions in the header on desktop', async ({ page }) => {
    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await expect(
        page.locator(
            '[data-testid="transactions-header-actions"] [data-testid="add-transaction-button"]',
        ),
    ).toBeAttached();
    await expect(
        page
            .locator('[data-testid="transactions-header-actions"]')
            .getByText('Categorize'),
    ).toBeVisible();
    // The old toolbar over the list is gone: no second export or analysis.
    await expect(page.locator('[aria-label="Export CSV"]')).toBeHidden();
    await expect(page.locator('[aria-label="Analysis"]')).toBeHidden();
    await page
        .locator(
            '[data-testid="transactions-header-actions"] [aria-label="More actions"]',
        )
        .click();
    await see(page, 'Apply rules to existing transactions');
    await page.locator('[role="menuitem"]:has-text("Export CSV")').click();
    await see(page, 'CSV downloaded');
});

test('leaves the account facet out of the chips toolbar on an account page', async ({
    page,
}) => {
    await page.goto(`/accounts/${fixture.savings.id}`);

    await see(page, 'Electricity bill May');
    await expect(page.locator('[data-testid="period-stepper"]')).toBeAttached();
    await page.locator('[data-testid="add-filter-button"]').click();
    await expect(
        page.locator(
            '[data-testid="add-filter-popover"] [role="menuitem"]:text-is("Category")',
        ),
    ).toBeAttached();
    await expect(
        page.locator(
            '[data-testid="add-filter-popover"] [role="menuitem"]:has-text("Account")',
        ),
    ).toBeHidden();
});

test('loads the next page of movements on demand', async ({ page }) => {
    // One page of rows plus ten, so the oldest is only reachable by loading more.
    await fixture.addOlderMovements(52);

    await page.goto('/transactions');

    await see(page, 'Weekly groceries market');
    await see(page, `${PAGE_SIZE} transactions loaded`);

    await clickLoadMore(page);
    await see(page, '60 transactions loaded');
    await see(page, 'Older movement 52');
});

test('always lists newest first under day headers, even from a bookmarked sort', async ({
    page,
}) => {
    await page.goto('/transactions?sort=creditor_name');

    // The first row is the header of the newest day and the first transaction
    // sits right under it; no heading offers another order.
    await see(page, 'Weekly groceries market');
    await expect(
        page.locator(
            'tr[data-index="0"][data-testid="transaction-day-header"]',
        ),
    ).toBeAttached();
    await expect(
        page.locator('tr[data-index="1"]').getByText('Weekly groceries market'),
    ).toBeVisible();
    await expect(page.locator('th button:not([role="checkbox"])')).toBeHidden();
});

test('sums up the filtered set and opens its analysis from there', async ({
    page,
}) => {
    await page.goto('/transactions');

    // With no filter there is nothing to sum up, so no summary at all.
    await see(page, 'Weekly groceries market');
    await expect(page.locator('[aria-label="Filter summary"]')).toBeHidden();
    await dontSee(page, 'View analysis');

    await addTransactionFilter(page, 'Label');
    await page.locator('[cmdk-item]:has-text("Holiday")').click();
    await see(page, 'Hotel in Lisbon');
    await dontSee(page, 'Weekly groceries market');

    await closeFilterPopover(page);
    // 120.00 and 34.00: two expenses, their total and their average.
    await expect(
        page
            .locator('[aria-label="Filter summary"]')
            .getByText('Total spending'),
    ).toBeVisible();
    await expect(
        page.locator('[aria-label="Filter summary"]').getByText('-$154.00'),
    ).toBeVisible();
    await expect(
        page.locator('[aria-label="Filter summary"]').getByText('-$77.00'),
    ).toBeVisible();
    await page.getByText('View analysis', { exact: true }).first().click();
    await expect(
        page.locator('[data-testid="analysis-drawer"]'),
    ).toBeAttached();
    await see(page, 'Total spent');
    // The same two movements, over the five days they span.
    await see(page, '$30.80');
    await see(page, '2 transactions');
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('captions the summary of a filtered set on a phone and opens its analysis from the row below', async ({
        page,
    }) => {
        const url = `/transactions?label_ids=${fixture.holiday.id}`;

        await page.goto(url);

        await expect(
            page
                .locator('[aria-label="Filter summary"]')
                .getByText('2 expenses · Holiday'),
        ).toBeVisible();
        await expect(
            page.locator('[aria-label="Filter summary"]').getByText('-$154.00'),
        ).toBeVisible();
        await expect(
            page.locator('[aria-label="Filter summary"]').getByText('Average'),
        ).toBeVisible();
        await expectScript(
            page,
            'document.documentElement.scrollWidth <= window.innerWidth',
        );
        // 16px from the screen's edges, as the framed list under it.
        await expectScript(
            page,
            'Math.round(document.querySelector(\'[aria-label="Filter summary"]\').getBoundingClientRect().left)',
            16,
        );
        await page.locator('[aria-label="Filter summary"] button').click();
        await expect(
            page.locator('[data-testid="analysis-drawer"]'),
        ).toBeAttached();
    });
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('filters from the phone sheet, reaching the list only on "See N transactions"', async ({
        page,
    }) => {
        await page.goto('/transactions');

        await see(page, 'Weekly groceries market');
        await expect(
            page.locator('[data-testid="filters-badge"]'),
        ).toBeHidden();
        await expect(
            page.locator('[data-testid="period-stepper"]'),
        ).toBeAttached();
        await page.locator('[data-testid="open-filters-sheet"]').click();
        await page
            .locator(
                '[data-testid="transaction-filters-sheet"] button:has-text("Expenses")',
            )
            .click();
        await page
            .locator('[data-testid="sheet-labels"] button:has-text("Labels")')
            .click();
        await page
            .locator('[data-testid="sheet-labels"] label:has-text("Holiday")')
            .click();
        // Counted for the draft, which has not reached the list yet.
        await expect(
            page
                .locator('[data-testid="apply-filters"]')
                .getByText('See 2 transactions'),
        ).toBeVisible();
        await expectQuery(page, 'label_ids', null);
        await page.locator('[data-testid="apply-filters"]').click();
        await expect(
            page.locator('[data-testid="transaction-filters-sheet"]'),
        ).toBeHidden();
        await expectQuery(page, 'label_ids', fixture.holiday.id);
        await expectQuery(page, 'amount_max', '0');
        await dontSee(page, 'Weekly groceries market');
        // Type and label; the period has its own stepper.
        await expect(
            page.locator('[data-testid="filters-badge"]').getByText('2'),
        ).toBeVisible();
        await expect(
            page
                .locator('[aria-label="Filter summary"]')
                .getByText('2 expenses · Holiday'),
        ).toBeVisible();
        await expectScript(
            page,
            'document.documentElement.scrollWidth <= window.innerWidth',
        );
        await page.locator('[aria-label="Filter summary"] button').click();
        await expect(
            page.locator('[data-testid="analysis-drawer"]'),
        ).toBeAttached();
    });
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('drops the sheet draft on ✕ and keeps the page actions in the phone header', async ({
        page,
    }) => {
        await page.goto('/transactions');

        await see(page, 'Weekly groceries market');
        // The search lines up with the framed list, 16px from the edge.
        await expectScript(
            page,
            'Math.round(document.querySelector(\'[data-testid="transaction-search"]\').closest("label").getBoundingClientRect().left)',
            16,
        );
        await page.locator('[data-testid="open-filters-sheet"]').click();
        await page
            .locator(
                '[data-testid="transaction-filters-sheet"] button:has-text("Income")',
            )
            .click();
        await page
            .locator(
                '[data-testid="transaction-filters-sheet"] [aria-label="Close"]',
            )
            .click();
        await expect(
            page.locator('[data-testid="transaction-filters-sheet"]'),
        ).toBeHidden();
        await expectQuery(page, 'amount_min', null);
        await see(page, 'Weekly groceries market');
        await page
            .locator(
                '[data-testid="transactions-header-actions"] [aria-label="More actions"]',
            )
            .click();
        await see(page, 'Categorize');
        await see(page, 'Apply rules to existing transactions');
        await page.locator('[role="menuitem"]:has-text("Export CSV")').click();
        await see(page, 'CSV downloaded');
    });
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('leaves the accounts out of the phone sheet on an account page', async ({
        page,
    }) => {
        const url = `/accounts/${fixture.savings.id}`;

        await page.goto(url);

        await see(page, 'Electricity bill May');
        await page.locator('[data-testid="open-filters-sheet"]').click();
        await expect(
            page.locator('[data-testid="sheet-categories"]'),
        ).toBeAttached();
        await expect(
            page.locator('[data-testid="sheet-accounts"]'),
        ).toBeHidden();
        await page
            .locator(
                '[data-testid="sheet-categories"] button:has-text("Categories")',
            )
            .click();
        await page
            .locator(
                '[data-testid="sheet-categories"] label:has-text("Utilities")',
            )
            .click();
        // Counted in the browser, over the account's own rows.
        await expect(
            page
                .locator('[data-testid="apply-filters"]')
                .getByText('See 2 transactions'),
        ).toBeVisible();
        await page.locator('[data-testid="apply-filters"]').click();
        await see(page, 'Electricity bill May');
        await dontSee(page, 'Hotel in Lisbon');
    });
});

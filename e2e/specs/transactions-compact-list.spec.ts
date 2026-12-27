import {
    clickLoadMore,
    config,
    dontSee,
    expect,
    expectScript,
    iPhone14Pro,
    loginAs,
    type Page,
    PAGE_SIZE,
    see,
    seedTransactionsPage,
    test,
    type TransactionsPage,
} from '../support';

let fixture: TransactionsPage;

/**
 * Below 56rem of room the transactions list turns from the table into a
 * compact list,
 * measured on the list rather than the window: beside the open sidebar a
 * laptop already gets the list.
 */
test.beforeEach(async ({ page }) => {
    // Bypass the Stripe-backed subscription gate; gating itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    fixture = await seedTransactionsPage();

    await loginAs(page, fixture.user);
});

async function visitTransactionListOnAPhone(page: Page) {
    await page.goto('/transactions');
}

test('draws the table on a wide screen and the compact list once the sidebar leaves no room for it', async ({
    page,
}) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/transactions');

    await expect(
        page.locator(
            '[data-testid="transaction-list-layout"][data-layout="table"]',
        ),
    ).toBeAttached();
    await expect(
        page.locator('tr:has-text("Weekly groceries market")'),
    ).toBeAttached();
    await page.setViewportSize({ width: 1024, height: 800 });
    await expect(
        page.locator(
            '[data-testid="transaction-list-layout"][data-layout="list"]',
        ),
    ).toBeAttached();
    await expect(page.getByText('table', { exact: true }).first()).toBeHidden();
    await expect(
        page.locator(
            '[data-testid="transaction-list-row"]:has-text("Weekly groceries market")',
        ),
    ).toBeAttached();
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('fits the compact list on a phone, under a band per day and with no sort menu', async ({
        page,
    }) => {
        await visitTransactionListOnAPhone(page);

        await see(page, 'Weekly groceries market');
        await expectScript(
            page,
            'document.documentElement.scrollWidth <= window.innerWidth',
        );
        await expect(
            page.locator('[data-testid="transaction-day-header"]').first(),
        ).toBeAttached();
        await dontSee(page, 'Sort by');
    });
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('frames the compact list 16px from the edges on a phone and keeps its plain frame beside the sidebar', async ({
        page,
    }) => {
        const frameOf = `    (() => {
        const list = document.querySelector('[data-testid="transaction-compact-list-rows"]');
        const rect = list.getBoundingClientRect();
        const style = getComputedStyle(list);
        return JSON.stringify({
            left: Math.round(rect.left),
            right: Math.round(window.innerWidth - rect.right),
            borderLeft: style.borderLeftWidth,
            borderTop: style.borderTopWidth,
            borderBottom: style.borderBottomWidth,
            topRadius: style.borderTopLeftRadius,
            bottomRadius: style.borderBottomLeftRadius,
        });
    })()`;

        await visitTransactionListOnAPhone(page);
        await see(page, 'Weekly groceries market');

        // Design D: 16px from either edge, 8px top corners, open at the bottom.
        expect(JSON.parse(await page.evaluate(frameOf))).toEqual({
            left: 16,
            right: 16,
            borderLeft: '1px',
            borderTop: '1px',
            borderBottom: '0px',
            topRadius: '8px',
            bottomRadius: '0px',
        });
        await expectScript(
            page,
            'document.documentElement.scrollWidth <= window.innerWidth',
        );

        // Beside the sidebar the list is compact too, but in a plain rounded box.
        await page.setViewportSize({
            width: 1024,
            height: 800,
        });
        await page.goto('/transactions');
        await expect(
            page.locator(
                '[data-testid="transaction-list-layout"][data-layout="list"]',
            ),
        ).toBeAttached();

        const framed = JSON.parse(String(await page.evaluate(frameOf)));
        expect(framed.left).toBeGreaterThan(16);
        expect(framed.borderLeft).toBe('1px');
        expect(framed.borderBottom).toBe('1px');
        expect(framed.bottomRadius).toBe('8px');
    });
});

test.describe(() => {
    test.use(iPhone14Pro);

    for (const [name, dark] of Object.entries({ light: false, dark: true })) {
        test(`draws the rows in design D's type and greys, light and dark (${name})`, async ({
            page,
        }) => {
            const styleOf = `    (() => {
        const row = [...document.querySelectorAll('[data-testid="transaction-list-row"]')]
            .find((el) => el.textContent.includes('Weekly groceries market'));
        const band = document.querySelector('[data-testid="transaction-day-header"]');
        const description = [...row.querySelectorAll('button')]
            .find((el) => el.textContent === 'Weekly groceries market');
        const detail = getComputedStyle(
            [...row.querySelectorAll('div')].find((el) => el.textContent.startsWith('Groceries')),
        );
        const total = getComputedStyle(band.lastElementChild);
        return JSON.stringify({
            lineHeight: getComputedStyle(description).lineHeight,
            detailColor: detail.color,
            detailSize: detail.fontSize,
            bandHeight: Math.round(band.getBoundingClientRect().height * 10) / 10,
            totalColor: total.color,
        });
    })()`;

            await page.goto('/transactions');
            if (dark) {
                await page.emulateMedia({ colorScheme: 'dark' });
            }
            await page.goto('/transactions');
            await see(page, 'Weekly groceries market');

            const grey = dark ? 'rgb(168, 168, 168)' : 'rgb(99, 99, 99)';
            expect(JSON.parse(await page.evaluate(styleOf))).toEqual({
                lineHeight: '21px',
                detailColor: grey,
                detailSize: '13px',
                bandHeight: 33.8,
                totalColor: grey,
            });
        });
    }
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('ticks a whole day from its band once rows are being picked', async ({
        page,
    }) => {
        await visitTransactionListOnAPhone(page);

        await see(page, 'Weekly groceries market');
        await dontSee(page, 'Select day');
        await page
            .locator('[aria-label="Select Weekly groceries market"]')
            .click();
        await expect(
            page
                .locator('[data-testid="bulk-selected-count"]')
                .getByText('1 transaction'),
        ).toBeVisible();
        // The first day is ticked already, so the first offer is the next day.
        // Exact text: a substring match would also catch "Deselect day".
        await see(page, 'Deselect day');
        await page.locator('button:text-is("Select day") >> nth=0').click();
        await expect(
            page
                .locator('[data-testid="bulk-selected-count"]')
                .getByText('2 transactions'),
        ).toBeVisible();
        await expect(
            page.locator('[aria-label="Select Monthly train pass"]'),
        ).toHaveAttribute('aria-pressed', 'true');
    });
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('duplicates a row and automates its categorization from the edit dialog on a phone', async ({
        page,
    }) => {
        await visitTransactionListOnAPhone(page);

        // With no row picked, a tap opens the edit dialog instead of the bulk bar.
        await page
            .locator(
                '[data-testid="transaction-list-row"]:has-text("Weekly groceries market")',
            )
            .click();
        await see(page, 'Edit Transaction');
        await expect(
            page.locator('[data-test="mobile-bulk-actions-bar"]'),
        ).toBeHidden();
        await page.locator('[data-testid="transaction-more-actions"]').click();
        await page.locator('[role="menuitem"]:has-text("Duplicate")').click();
        await see(page, 'Add Transaction');
        await expect(page.locator('#description')).toHaveValue(
            'Weekly groceries market',
        );
        await dontSee(page, 'Edit Transaction');
        await page.locator('#description').press('Escape');
        await page
            .locator(
                '[data-testid="transaction-list-row"]:has-text("Weekly groceries market")',
            )
            .click();
        await page.locator('[data-testid="transaction-more-actions"]').click();
        await page.locator('[role="menuitem"]:has-text("Create rule")').click();
        await see(
            page,
            'so future transactions with this description are categorized automatically',
        );
        await dontSee(page, 'Edit Transaction');
    });
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('loads the next page of rows with the button below them', async ({
        page,
    }) => {
        await fixture.addOlderMovements(52);

        await visitTransactionListOnAPhone(page);

        await see(page, `${PAGE_SIZE} transactions loaded`);

        await clickLoadMore(page);
        await see(page, '60 transactions loaded');
        await page.evaluate(
            'window.scrollTo(0, document.documentElement.scrollHeight)',
        );
        await see(page, 'Older movement 52');
    });
});

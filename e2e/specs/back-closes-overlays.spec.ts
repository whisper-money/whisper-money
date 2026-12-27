import {
    config,
    createMonthlySummary,
    createUser,
    day,
    expect,
    expectPath,
    fakeCardBrowser,
    forgetStoredCards,
    loginAs,
    notifySummaryReady,
    type Page,
    recurringChargesHistory,
    type Row,
    see,
    test,
    travelTo,
} from '../support';

/**
 * The browser's back (a phone's back gesture) closes what the Transactions
 * page opened on top of itself, innermost first, instead of leaving for the
 * page before it.
 */
let user: Row;

test.beforeEach(async ({ page }) => {
    await config({ 'subscriptions.enabled': false });

    // A frozen clock: the history below is built for this day, and a charge more
    // than a week overdue counts as stopped, so on a later date Netflix would
    // drop out of the recurring charges panel.
    await travelTo(day('2026-11-26 12:00:00'));

    user = await createUser(
        { currency_code: 'EUR' },
        'onboarded',
        'paywallSeen',
    );
    await recurringChargesHistory(user);

    await loginAs(page, user);
});

test.afterEach(async () => {
    await forgetStoredCards();
});

/**
 * Opens Transactions coming from the Dashboard, so there is a page to go back
 * to, once its list has loaded: a click before that can miss on a slow run.
 */
async function transactionsFromDashboard(
    page: Page,
    width: number,
    height: number,
) {
    await page.setViewportSize({ width: width, height: height });
    await page.goto('/dashboard');

    await page.goto('/transactions');
    await see(page, '39 transactions loaded');
}

async function ringBellOnce(): Promise<void> {
    await fakeCardBrowser();

    const summary = await createMonthlySummary({ user_id: user.id }, 'sent');
    await notifySummaryReady(user, summary);
}

async function goBack(page: Page) {
    await page.evaluate('window.history.back()');

    await page.waitForTimeout(1000);
}

/**
 * Tags the page's header button, so a back that remounted the page (Inertia
 * restoring it from history) shows as the tag being gone.
 */
async function tagPage(page: Page) {
    await page.evaluate(
        "document.querySelector('[data-testid=\"recurring-charges-button\"]').dataset.tag = 'kept'",
    );
}

async function assertNotRemounted(page: Page) {
    await expect(
        page.locator(
            '[data-testid="recurring-charges-button"][data-tag="kept"]',
        ),
    ).toBeAttached();
}

test('closes a recurring charge, then the panel, before leaving the page', async ({
    page,
}) => {
    await transactionsFromDashboard(page, 390, 844);
    await page.locator('[data-testid="recurring-charges-button"]').click();
    await expect(
        page.locator('[data-test="recurring-charges-panel"]'),
    ).toBeVisible();
    await page.getByText('Netflix', { exact: true }).first().click();
    await expect(
        page.locator('[data-test="recurring-charge-detail"]'),
    ).toBeVisible();
    await tagPage(page);

    await goBack(page);
    await assertNotRemounted(page);
    await expectPath(page, '/transactions');
    await expect(
        page.locator('[data-test="recurring-charge-detail"]'),
    ).toBeHidden();
    await expect(
        page.locator('[data-test="recurring-charges-list"]'),
    ).toBeVisible();

    await goBack(page);
    await assertNotRemounted(page);
    await expectPath(page, '/transactions');
    await expect(
        page.locator('[data-test="recurring-charges-panel"]'),
    ).toBeHidden();

    await goBack(page);
    await expectPath(page, '/dashboard');
});

test('closes the transaction dialog before leaving the page', async ({
    page,
}) => {
    await transactionsFromDashboard(page, 390, 844);
    await page.getByText('MAPFRE HOGAR', { exact: true }).first().click();
    await expect(page.locator('[role="dialog"]')).toBeVisible();
    await tagPage(page);

    await goBack(page);
    await assertNotRemounted(page);
    await expectPath(page, '/transactions');
    await expect(page.locator('[role="dialog"]')).toBeHidden();
    await see(page, 'MAPFRE HOGAR');

    await goBack(page);
    await expectPath(page, '/dashboard');
});

test('leaves the page as before once the dialog closed from its own button', async ({
    page,
}) => {
    await transactionsFromDashboard(page, 1440, 900);
    await page.getByText('MAPFRE HOGAR', { exact: true }).first().click();
    await expect(page.locator('[role="dialog"]')).toBeVisible();
    await tagPage(page);
    await page.locator('[role="dialog"] [data-slot="dialog-close"]').click();
    await page.waitForTimeout(1000);
    await expect(page.locator('[role="dialog"]')).toBeHidden();
    await assertNotRemounted(page);

    await goBack(page);
    await expectPath(page, '/dashboard');
});

/**
 * Opens the user menu sheet from the bottom bar's More tab, with the tab
 * tagged so a back that remounted the page shows as the tag being gone.
 */
async function openUserMenuSheet(page: Page) {
    await page.evaluate(
        "document.querySelector('[data-test=\"mobile-nav-more\"]').dataset.tag = 'kept'",
    );

    await page.locator('[data-test="mobile-nav-more"]').click();
    await expect(page.locator('[data-testid="user-menu-sheet"]')).toBeVisible();
}

async function assertMenuNotRemounted(page: Page) {
    await expect(
        page.locator('[data-test="mobile-nav-more"][data-tag="kept"]'),
    ).toBeAttached();
}

test('closes the user menu sheet before leaving the page', async ({ page }) => {
    await transactionsFromDashboard(page, 390, 844);
    await openUserMenuSheet(page);

    await goBack(page);
    await assertMenuNotRemounted(page);
    await expectPath(page, '/transactions');
    await expect(page.locator('[data-testid="user-menu-sheet"]')).toBeHidden();

    await goBack(page);
    await expectPath(page, '/dashboard');
});

test('leaves a level of the user menu sheet, then the sheet, before leaving the page', async ({
    page,
}) => {
    await transactionsFromDashboard(page, 390, 844);
    await openUserMenuSheet(page);
    await page
        .locator('[data-testid="user-menu-sheet"] [data-level="settings"]')
        .click();
    await expect(
        page.locator('[data-testid="user-menu-sheet"] h2[tabindex="-1"]'),
    ).toBeVisible();

    await goBack(page);
    await assertMenuNotRemounted(page);
    await expectPath(page, '/transactions');
    await expect(
        page.locator('[data-testid="user-menu-sheet"] [data-level="settings"]'),
    ).toBeVisible();
    await expect(
        page.locator('[data-testid="user-menu-sheet"] h2[tabindex="-1"]'),
    ).toBeHidden();

    await goBack(page);
    await assertMenuNotRemounted(page);
    await expectPath(page, '/transactions');
    await expect(page.locator('[data-testid="user-menu-sheet"]')).toBeHidden();

    await goBack(page);
    await expectPath(page, '/dashboard');
});

test('keeps the visit when an entry of the user menu sheet navigates', async ({
    page,
}) => {
    await transactionsFromDashboard(page, 390, 844);
    await openUserMenuSheet(page);
    await page
        .locator('[data-testid="user-menu-sheet"] a[href$="/budgets"]')
        .click();
    await page.waitForTimeout(1000);
    await expectPath(page, '/budgets');
    await expect(page.locator('[data-testid="user-menu-sheet"]')).toBeHidden();

    await goBack(page);
    await expectPath(page, '/transactions');
    await goBack(page);
    await expectPath(page, '/dashboard');
});

test('keeps the visit when an entry inside a level of the user menu sheet navigates', async ({
    page,
}) => {
    await transactionsFromDashboard(page, 390, 844);
    await openUserMenuSheet(page);
    await page
        .locator('[data-testid="user-menu-sheet"] [data-level="settings"]')
        .click();
    await page
        .locator(
            '[data-testid="user-menu-sheet"] a[href$="/settings/notifications"]',
        )
        .click();
    await page.waitForTimeout(1000);
    await expectPath(page, '/settings/notifications');
    await expect(page.locator('[data-testid="user-menu-sheet"]')).toBeHidden();

    await goBack(page);
    await expectPath(page, '/transactions');
    await goBack(page);
    await expectPath(page, '/dashboard');
});

test('keeps the visit when the entry tapped was already prefetched', async ({
    page,
}) => {
    // A prefetched visit can resolve before the sheet's entry is popped.
    await transactionsFromDashboard(page, 390, 844);
    await openUserMenuSheet(page);
    await page
        .locator('[data-testid="user-menu-sheet"] a[href$="/budgets"]')
        .hover();
    await page.waitForTimeout(2000);
    await page
        .locator('[data-testid="user-menu-sheet"] a[href$="/budgets"]')
        .click();
    await page.waitForTimeout(1000);
    await expectPath(page, '/budgets');
    await expect(page.locator('[data-testid="user-menu-sheet"]')).toBeHidden();

    await goBack(page);
    await expectPath(page, '/transactions');
    await goBack(page);
    await expectPath(page, '/dashboard');
});

/**
 * The bell's panel, a drawer on a phone, with one notification in it so it
 * has its "View all" link.
 */
async function openNotificationsDrawer(page: Page) {
    await tagPage(page);

    await page.locator('header button[aria-label*="otification"]').click();
    await expect(page.locator('[data-vaul-drawer]')).toBeVisible();
}

test('closes the notifications drawer before leaving the page', async ({
    page,
}) => {
    await ringBellOnce();
    await transactionsFromDashboard(page, 390, 844);
    await openNotificationsDrawer(page);

    await goBack(page);
    await assertNotRemounted(page);
    await expectPath(page, '/transactions');
    await expect(page.locator('[data-vaul-drawer]')).toBeHidden();

    await goBack(page);
    await expectPath(page, '/dashboard');
});

test('keeps the visit when the notifications drawer closes and navigates', async ({
    page,
}) => {
    // The drawer closes on the tap, and its entry's pop is still on its way
    // when the visit pushes the next page.
    await ringBellOnce();
    await transactionsFromDashboard(page, 390, 844);
    await openNotificationsDrawer(page);
    await page
        .getByText('View all notifications', { exact: true })
        .first()
        .click();
    await page.waitForTimeout(1000);
    await expectPath(page, '/notifications');
    await expect(page.locator('[data-vaul-drawer]')).toBeHidden();

    await goBack(page);
    await expectPath(page, '/transactions');
    await goBack(page);
    await expectPath(page, '/dashboard');
});

test('closes the delete confirmation the transaction dialog hands over to', async ({
    page,
}) => {
    // Delete, in the dialog's More actions menu, closes the dialog and opens
    // the confirmation in one go: the confirmation's entry waits for the
    // dialog's to be popped.
    await transactionsFromDashboard(page, 390, 844);
    await page.getByText('MAPFRE HOGAR', { exact: true }).first().click();
    await expect(page.locator('[role="dialog"]')).toBeVisible();
    await tagPage(page);
    await page
        .locator('[role="dialog"] [data-testid="transaction-more-actions"]')
        .click();
    await page.locator('[role="menuitem"]:has-text("Delete")').click();
    await expect(page.locator('[role="alertdialog"]')).toBeVisible();

    await goBack(page);
    await assertNotRemounted(page);
    await expectPath(page, '/transactions');
    await expect(page.locator('[role="alertdialog"]')).toBeHidden();
    await expect(page.locator('[role="dialog"]')).toBeHidden();

    await goBack(page);
    await expectPath(page, '/dashboard');
});

test('keeps the visit when a link in a closing dialog has been prefetched', async ({
    page,
}) => {
    // A prefetched visit pushes the next page at once, before the drawer's
    // own entry is popped: the visit takes that entry out from under it.
    await ringBellOnce();
    await transactionsFromDashboard(page, 390, 844);
    await openNotificationsDrawer(page);
    await page
        .getByText('View all notifications', { exact: true })
        .first()
        .hover();
    await page.waitForTimeout(2000);
    await page
        .getByText('View all notifications', { exact: true })
        .first()
        .click();
    await page.waitForTimeout(1000);
    await expectPath(page, '/notifications');

    await goBack(page);
    await expectPath(page, '/transactions');
    await goBack(page);
    await expectPath(page, '/dashboard');
});

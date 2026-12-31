import type { Locator } from '@playwright/test';
import {
    ANIMATIONS_SETTLED,
    createTransaction,
    expect,
    expectScript,
    iPhone15,
    loginAs,
    now,
    type Page,
    seedTransactionsPage,
    test,
    update,
} from '../support';

/**
 * The "N uncategorized transactions" notice stays up until it is answered, over
 * the bottom of the page. On a phone it must leave the other toasts, an open
 * dialog and the end of a list within reach.
 */
test.use(iPhone15);

const notice = (page: Page) =>
    page.locator('[data-sonner-toast]', {
        hasText: 'uncategorized transactions',
    });

test.beforeEach(async ({ page }) => {
    const { user, checking } = await seedTransactionsPage();
    // The setup card asks for the same work, and the notice waits for it.
    await update(user, { dashboard_setup_dismissed_at: now() });
    await createTransaction.many(3, (index) => ({
        user_id: user.id,
        account_id: checking.id,
        category_id: null,
        description: `Unsorted ${index}`,
        transaction_date: now().toDateString(),
    }));

    await loginAs(page, user);
    await page.goto('/transactions');
    await expect(notice(page)).toContainText('3 uncategorized transactions');
});

/** `upper` ends above where `lower` starts, once both have come to rest. */
async function expectAbove(upper: Locator, lower: Locator) {
    await expect(async () => {
        const [above, below] = await Promise.all([
            upper.boundingBox(),
            lower.boundingBox(),
        ]);
        expect(above!.y + above!.height).toBeLessThanOrEqual(below!.y);
    }).toPass({ timeout: 5_000 });
}

test('steps aside for the edit dialog and comes back with the count, under the confirmation', async ({
    page,
}) => {
    await page
        .locator('[data-testid="transaction-list-row"]', {
            hasText: 'Unsorted 0',
        })
        .click();
    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    await expect(notice(page)).toBeHidden();

    await dialog.getByText('Uncategorized').click();
    await page.locator('[cmdk-item]:has-text("Utilities")').click();
    await dialog.getByRole('button', { name: 'Save Changes' }).click();

    await expect(notice(page)).toContainText('2 uncategorized transactions');
    const confirmation = page.locator(
        '[data-sonner-toast][data-front="true"]',
        { hasText: 'Transaction categorized' },
    );
    await expectScript(page, ANIMATIONS_SETTLED);
    await expectAbove(confirmation, notice(page));

    // A trial click fails when something else would take the tap.
    await confirmation
        .getByRole('button', { name: 'Create rule' })
        .click({ trial: true });
    await notice(page)
        .getByRole('link', { name: 'Categorize' })
        .click({ trial: true });

    await notice(page).getByText('Not now').click();
    await expect(notice(page)).toHaveCount(0);
});

test('lets the last row of the list scroll clear of it', async ({ page }) => {
    await page.evaluate(() =>
        window.scrollTo(0, document.documentElement.scrollHeight),
    );

    const lastRow = page.locator('[data-testid="transaction-list-row"]').last();
    await expectScript(page, ANIMATIONS_SETTLED);
    await expectAbove(lastRow, notice(page));
});

test('is out of the way of the full-screen flows, and back after them', async ({
    page,
}) => {
    await page.goto('/transactions/categorize');
    await expect(notice(page)).toBeAttached();
    await expect(notice(page)).toBeHidden();

    await page.locator('header a').first().click();
    await expect(notice(page)).toBeVisible();
});

test('stays centered above the tab bar at every width that shows it', async ({
    page,
}) => {
    const tabBar = page.locator('[data-test="mobile-nav"]');

    // Resized live, as unfolding a phone does. Sonner's own mobile styles end
    // at 600px, and the tab bar at 768px.
    for (const width of [600, 601, 767, 390]) {
        await page.setViewportSize({ width, height: 700 });
        await expect(tabBar).toBeVisible();
        await expectAbove(notice(page), tabBar);

        const { x, width: noticeWidth } = (await notice(page).boundingBox())!;
        expect(Math.abs(x + noticeWidth / 2 - width / 2)).toBeLessThan(1);
    }
});

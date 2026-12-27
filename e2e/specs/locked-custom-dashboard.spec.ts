import {
    config,
    createDashboard,
    createDashboardWidget,
    createUser,
    createWidgetDefinition,
    dontSee,
    expect,
    fakeCurrencyApi,
    iPhoneSE,
    loginAs,
    now,
    type Row,
    see,
    systemWidget,
    test,
} from '../support';

/**
 * A user whose Standard plan ended opens a dashboard they built while on it:
 * placeholders at each widget's size, blurred, under a notice to upgrade, and
 * nothing of the widgets themselves on the page.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': true });
    await fakeCurrencyApi();
});

async function lapsedUserWithDashboard() {
    const user = await createUser(
        { paywall_seen_at: now() },
        'onboarded',
        'formerSubscriber',
    );
    const widget = await createWidgetDefinition({
        user_id: user.id,
        name: 'Groceries by month',
    });
    const dashboard = await createDashboard({ user_id: user.id, name: 'Mine' });
    await createDashboardWidget(
        { dashboard_id: dashboard.id, position: 0, width: '1/2', height: 'l' },
        systemWidget('net-worth'),
    );
    await createDashboardWidget({
        dashboard_id: dashboard.id,
        system_widget: null,
        widget_definition_id: widget.id,
        position: 1,
        width: '1/2',
        height: 'm',
    });

    return [user, dashboard] as const;
}

for (const [name, dark] of Object.entries({ light: false, dark: true })) {
    test(`draws a dashboard off the plan as blurred placeholders under a notice to upgrade (${name})`, async ({
        page,
    }) => {
        const [user, dashboard] = await lapsedUserWithDashboard();

        await loginAs(page, user);

        await page.goto(`/dashboard?dashboard=${dashboard.id}`);

        if (dark) {
            await page.emulateMedia({ colorScheme: 'dark' });
        }

        await see(page, 'Your dashboard is waiting for you');
        await see(page, 'See plans');
        await expect(page.locator('[data-widget-placeholder]')).toHaveCount(2);
        await expect(
            page.locator('[data-testid="dashboard-grid"]'),
        ).toBeHidden();
        await dontSee(page, 'Groceries by month');
        await dontSee(page, 'Net Worth Evolution');
        await expect(page.locator('button:has-text("Edit")')).toBeHidden();
    });
}

test.describe(() => {
    test.use(iPhoneSE);

    test('fits the notice and the placeholders on a phone', async ({
        page,
    }) => {
        const [user, dashboard] = await lapsedUserWithDashboard();

        await loginAs(page, user);

        await page.goto('/dashboard');
        await page.goto(`/dashboard?dashboard=${dashboard.id}`);
        await see(page, 'Your dashboard is waiting for you');

        const overflow = await page.evaluate<Row>(`    (() => {
        const main = document.querySelector('[data-slot="sidebar-inset"]');

        return main.scrollWidth - main.clientWidth;
    })()`);

        expect(overflow).toBeLessThanOrEqual(0);
    });
});

test('tells a user off the plan that new dashboards are part of Standard', async ({
    page,
}) => {
    const [user] = await lapsedUserWithDashboard();

    await loginAs(page, user);

    await page.goto('/dashboard');
    await page.locator('[aria-label="Switch dashboard"]').click();
    await page.getByText('New dashboard', { exact: true }).first().click();
    await see(page, 'is part of the Standard plan');
    await see(page, 'See plans');
    await expect(page.locator('#dashboard-name')).toBeHidden();
});

test('shows the AI dashboard guide off the plan under a Standard plan banner', async ({
    page,
}) => {
    const [user] = await lapsedUserWithDashboard();

    await loginAs(page, user);

    await page.goto('/dashboard');
    await page.locator('[aria-label="Switch dashboard"]').click();
    await page
        .getByText('Create a dashboard with AI', { exact: true })
        .first()
        .click();
    await expect(
        page.locator('[data-testid="ai-dashboard-guide"]'),
    ).toBeVisible();
    await expect(
        page.locator('[data-testid="ai-dashboard-guide-plan-banner"]'),
    ).toBeVisible();
    await see(page, "It's a Standard plan feature");
    await see(page, 'Connect your assistant');
    await see(page, 'See plans');
});

test.describe(() => {
    test.use(iPhoneSE);

    test('opens the AI dashboard guide as a bottom drawer on a phone', async ({
        page,
    }) => {
        const [user] = await lapsedUserWithDashboard();

        await loginAs(page, user);

        await page.goto('/dashboard');
        await page.locator('[aria-label="Switch dashboard"]').click();
        await page
            .getByText('Create a dashboard with AI', { exact: true })
            .first()
            .click();
        await expect(
            page.locator(
                '[data-testid="ai-dashboard-guide"][data-vaul-drawer-direction="bottom"]',
            ),
        ).toBeVisible();
        await expect(
            page.locator('[data-testid="ai-dashboard-guide-plan-banner"]'),
        ).toBeVisible();
    });
});

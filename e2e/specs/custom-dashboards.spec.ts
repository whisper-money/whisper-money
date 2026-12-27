import {
    config,
    count,
    createDashboard,
    createDashboardWidget,
    createUser,
    dontSee,
    expect,
    fakeCurrencyApi,
    fresh,
    iPhoneSE,
    loginAs,
    type Page,
    row,
    type Row,
    rows,
    see,
    systemWidget,
    test,
    update,
} from '../support';

/**
 * The dashboard picker and the 12-column grid of the user's own dashboards.
 */
test.beforeEach(async () => {
    // With subscriptions off every user has the paid plan.
    await config({ 'subscriptions.enabled': false });
    await fakeCurrencyApi();
});

/**
 * Drags one widget by its handle onto another. Playwright's drag moves the
 * pointer once, and dnd-kit only starts a drag after it has moved a few
 * pixels, so the pointer walks there in steps instead.
 */
async function dragWidget(page: Page, from: string, to: string): Promise<void> {
    await page.evaluate(`    (async () => {
        const handle = document.querySelector('[data-widget="${from}"] [aria-label="Drag to reorder"]');
        const target = document.querySelector('[data-widget="${to}"]').getBoundingClientRect();
        const start = handle.getBoundingClientRect();
        const from = { x: start.x + start.width / 2, y: start.y + start.height / 2 };
        const to = { x: target.x + 24, y: target.y + 24 };
        const fire = (type, point, on = document) => on.dispatchEvent(new PointerEvent(type, {
            bubbles: true, cancelable: true, isPrimary: true, pointerId: 1, button: 0, buttons: 1,
            clientX: point.x, clientY: point.y,
        }));
        const pause = () => new Promise((resolve) => setTimeout(resolve, 16));

        fire('pointerdown', from, handle);
        for (let step = 1; step <= 20; step++) {
            fire('pointermove', {
                x: from.x + ((to.x - from.x) * step) / 20,
                y: from.y + ((to.y - from.y) * step) / 20,
            });
            await pause();
        }
        fire('pointerup', to);
    })()`);
}

test('builds two dashboards, edits their widgets and picks the default one', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/dashboard');
    await see(page, 'Net Worth Evolution');
    await page.locator('[aria-label="Switch dashboard"]').click();
    await page.getByText('New dashboard', { exact: true }).first().click();
    await page.locator('[name="name"]').fill('Monthly review');
    await page.getByText('Create', { exact: true }).first().click();
    await see(page, 'This dashboard is empty');

    const monthly = await row('dashboards', { name: 'Monthly review' });
    expect(await count('dashboards', { user_id: user.id })).toBe(1);

    // The empty state adds the first widget and opens edit mode.
    await page.getByText('Add widget', { exact: true }).first().click();
    await page.locator('[role="menuitem"]:has-text("Top labels")').click();
    await see(page, 'Done');
    await expect(
        page.locator('[aria-label="Resize Top labels"]'),
    ).toBeAttached();

    await page.waitForTimeout(500);
    await page.getByText('Add widget', { exact: true }).first().click();
    await page.locator('[role="menuitem"]:has-text("Cashflow")').click();
    await expect(page.locator('[aria-label="Resize Cashflow"]')).toBeAttached();

    await page.waitForTimeout(500);
    await page.getByText('Add widget', { exact: true }).first().click();
    await page
        .locator('[role="menuitem"]:has-text("Net Worth Evolution")')
        .click();
    await expect(
        page.locator('[aria-label="Resize Net Worth Evolution"]'),
    ).toBeAttached();

    expect(
        (
            await rows(
                'dashboard_widgets',
                { dashboard_id: monthly.id },
                'position',
            )
        ).map((row) => row.system_widget),
    ).toEqual(['top-labels', 'cashflow', 'net-worth']);

    // Only the sizes the widget admits are offered: cashflow has one height.
    await page.locator('[aria-label="Resize Cashflow"]').click();
    await see(page, 'Width');
    await dontSee(page, 'Height');
    await dontSee(page, 'A third');
    await page.locator('[role="menuitemradio"]:has-text("Half")').click();

    await expect
        .poll(
            async () =>
                (
                    await row('dashboard_widgets', {
                        dashboard_id: monthly.id,
                        system_widget: 'cashflow',
                    })
                ).width,
        )
        .toBe('1/2');

    // Drag net worth to the front.
    await dragWidget(page, 'net-worth', 'top-labels');

    await expect
        .poll(
            async () =>
                (
                    await rows(
                        'dashboard_widgets',
                        { dashboard_id: monthly.id },
                        'position',
                    )
                )[0].system_widget,
        )
        .toBe('net-worth');

    // Removing is optimistic and sticks.
    await page.locator('[aria-label="Remove Top labels"]').click();
    await expect(page.locator('[aria-label="Resize Top labels"]')).toBeHidden();

    await expect
        .poll(
            async () =>
                await count('dashboard_widgets', { dashboard_id: monthly.id }),
        )
        .toBe(2);

    await page.getByText('Done', { exact: true }).first().click();
    await expect(page.locator('[aria-label="Resize Cashflow"]')).toBeHidden();
    await expect(
        page.locator(
            '[data-testid="dashboard-grid"] [data-widget="net-worth"]',
        ),
    ).toBeAttached();

    // A second dashboard, then make the first one the default.
    await page.locator('[aria-label="Switch dashboard"]').click();
    await page.getByText('New dashboard', { exact: true }).first().click();
    await page.locator('[name="name"]').fill('Spending');
    await page.getByText('Create', { exact: true }).first().click();
    await see(page, 'This dashboard is empty');
    await page.locator('[aria-label="Switch dashboard"]').click();
    await page.getByText('Manage dashboards', { exact: true }).first().click();
    await page
        .locator('[aria-label="Make Monthly review the default dashboard"]')
        .click();
    await expect(
        page.locator('[aria-label="Default dashboard"]'),
    ).toBeAttached();

    await expect
        .poll(async () => (await fresh(user)).default_dashboard_id)
        .toBe(monthly.id);
    expect(await count('dashboards', { user_id: user.id })).toBe(2);

    // The app now opens on it, and the system dashboard is still a click away.

    await page.goto('/dashboard');
    await expect(
        page.locator(
            '[data-testid="dashboard-grid"] [data-widget="net-worth"]',
        ),
    ).toBeAttached();
    await see(page, 'Monthly review');
    await page.locator('[aria-label="Switch dashboard"]').click();
    await page.locator('[role="menuitem"]:has-text("Overview")').click();
    await see(page, 'Overview of your financial health');
    await expect(page.locator('[data-testid="dashboard-grid"]')).toBeHidden();
});

test('reorders widgets with the keyboard', async ({ page }) => {
    const user = await createUser({}, 'onboarded');
    const dashboard = await createDashboard({ user_id: user.id });
    const first = await createDashboardWidget(
        { dashboard_id: dashboard.id, position: 0 },
        systemWidget('top-categories'),
    );
    await createDashboardWidget(
        { dashboard_id: dashboard.id, position: 1 },
        systemWidget('net-worth'),
    );

    await loginAs(page, user);

    await page.goto(`/dashboard?dashboard=${dashboard.id}`);
    await page.getByText('Edit', { exact: true }).first().click();

    await page.evaluate(
        '    document.querySelector(\'[data-widget="top-categories"] [aria-label="Drag to reorder"]\').focus()',
    );
    await page
        .locator(
            '[data-widget="top-categories"] [aria-label="Drag to reorder"]',
        )
        .press('Space');
    await page.waitForTimeout(200);
    await page
        .locator(
            '[data-widget="top-categories"] [aria-label="Drag to reorder"]',
        )
        .press('ArrowDown');
    await page.waitForTimeout(200);
    await page
        .locator(
            '[data-widget="top-categories"] [aria-label="Drag to reorder"]',
        )
        .press('Space');

    await expect.poll(async () => (await fresh(first)).position).toBe(1);
});

test.describe(() => {
    test.use(iPhoneSE);

    test('fits a phone: every widget full width, keeping its height', async ({
        page,
    }) => {
        const user = await createUser({}, 'onboarded');
        const dashboard = await createDashboard({ user_id: user.id });
        await update(user, { default_dashboard_id: dashboard.id });
        await createDashboardWidget(
            {
                dashboard_id: dashboard.id,
                position: 0,
                width: '1/2',
                height: 'l',
            },
            systemWidget('net-worth'),
        );
        await createDashboardWidget(
            {
                dashboard_id: dashboard.id,
                position: 1,
                width: '1/2',
                height: 'm',
            },
            systemWidget('top-categories'),
        );

        await loginAs(page, user);

        await page.goto('/dashboard');
        await expect(
            page.locator(
                '[data-testid="dashboard-grid"] [data-widget="net-worth"]',
            ),
        ).toBeAttached();
        // Measure the loaded widgets: a loading skeleton is as tall as its
        // placeholder rows, so measuring before the deferred props arrive
        // races the server.
        await expect(
            page.locator('[data-testid="dashboard-grid"][aria-busy="false"]'),
        ).toBeAttached();

        const layout = await page.evaluate<Row>(`    (() => {
        const grid = document.querySelector('[data-testid="dashboard-grid"]');
        const cell = (id) => grid.querySelector(\`[data-widget="\${id}"]\`).getBoundingClientRect();
        const main = document.querySelector('[data-slot="sidebar-inset"]');

        return {
            grid: grid.getBoundingClientRect().width,
            netWorth: cell('net-worth'),
            topCategories: cell('top-categories'),
            overflow: main.scrollWidth - main.clientWidth,
        };
    })()`);

        expect(layout.overflow).toBeLessThanOrEqual(0);
        expect(layout.netWorth.width).toEqual(layout.grid);
        expect(layout.topCategories.width).toEqual(layout.grid);
        expect(layout.netWorth.height).toBeGreaterThan(
            layout.topCategories.height * 2,
        );
    });
});

test('opens the guide to building a dashboard with AI from the picker', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');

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
    await see(page, 'Connect your assistant');
    await see(page, 'Ask for your dashboard');
    await see(page, 'Open it here');
    await see(page, 'Open AI Connector');
    await expect(
        page.locator('[data-testid="ai-dashboard-guide-plan-banner"]'),
    ).toBeHidden();
});

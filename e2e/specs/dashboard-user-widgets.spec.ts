import {
    attachLabel,
    config,
    count,
    createAccount,
    createCategory,
    createCompiledWidget,
    createDashboard,
    createDashboardWidget,
    createLabel,
    createTransaction,
    createUser,
    dontSee,
    expect,
    expectPath,
    fakeCurrencyApi,
    fresh,
    iPhone15,
    iPhoneSE,
    loginAs,
    notNull,
    type Page,
    placeWidget,
    type Row,
    row,
    see,
    systemWidget,
    test,
    update,
    updateWidget,
} from '../support';

/**
 * User widgets on the real dashboard, saved through WidgetDefinitionService
 * from the fixtures in tests/Fixtures/widgets/valid, as the agent's tools
 * will save them: their data, their errors, their versions and safe mode.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });
    await fakeCurrencyApi();
});

function groceriesManifest() {
    return {
        name: 'Groceries by month',
        size: { width: '1/2', height: 'm', allowed_widths: ['1/2', '1/1'] },
        data: {
            groceries: {
                endpoint: 'GET /transactions',
                params: { from: '2026-01-01' },
                paginate: 'all',
            },
        },
    };
}

/**
 * The groceries widget, written against what `GET /transactions` really
 * answers. The fixtures in tests/Fixtures/widgets/valid exercise the
 * compiler and the runtime with made-up data of their own shape.
 */
function groceriesWidgetSource(): string {
    return `import { formatMoney, useWidgetData, useWidgetEnv } from '@whisper-money/widget-sdk';
import { ShoppingCart } from 'lucide-react';

export default function Groceries() {
    const { groceries } = useWidgetData();
    const { currency } = useWidgetEnv();
    const total = groceries.data.reduce((sum, row) => sum + Math.abs(row.amount), 0);
    const last = groceries.data.map((row) => row.transaction_date).sort().at(-1);

    return (
        <div className="flex h-full flex-col gap-2 p-4">
            <h3 className="flex items-center gap-2 text-sm font-medium text-muted-foreground">
                <ShoppingCart size={14} />
                Supermercado este año
            </h3>
            <p className="text-2xl font-semibold tabular-nums">{formatMoney(total, currency)}</p>
            <p className="text-xs text-muted-foreground">{groceries.data.length} compras · última el {last}</p>
        </div>
    );
}`;
}

/** A component that reads data its manifest never asked for, and throws. */
function crashingWidgetSource(): string {
    return `import { useWidgetData } from '@whisper-money/widget-sdk';

export default function Crashes() {
    const { missing } = useWidgetData();

    return <p>{missing.length}</p>;
}`;
}

/**
 * A user with a dashboard of their own as the default one with the net worth
 * chart, and a groceries widget saved by their agent on it.
 */
async function dashboardWithUserWidget() {
    const user = await createUser({}, 'onboarded');

    const account = await createAccount({ user_id: user.id });
    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        transaction_date: '2026-09-03',
        amount: -4210,
    });
    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        transaction_date: '2026-10-11',
        amount: -3890,
    });

    const dashboard = await createDashboard({ user_id: user.id, name: 'Mine' });
    await update(user, { default_dashboard_id: dashboard.id });
    await createDashboardWidget(
        { dashboard_id: dashboard.id, position: 0, width: '1/2', height: 'm' },
        systemWidget('net-worth'),
    );

    const widget = await createCompiledWidget(
        user,
        groceriesManifest(),
        groceriesWidgetSource(),
    );
    await placeWidget(user, dashboard, widget);

    return [user, dashboard, widget] as const;
}

function userWidgetCell(widget: Row): string {
    return `[data-user-widget="${widget.id}"]`;
}

for (const [name, dark] of Object.entries({ light: false, dark: true })) {
    test(`draws a saved user widget next to the system ones, with its data (${name})`, async ({
        page,
    }) => {
        const [user, , widget] = await dashboardWithUserWidget();
        await loginAs(page, user);

        await page.goto('/dashboard');

        if (dark) {
            await page.emulateMedia({ colorScheme: 'dark' });
        }

        await see(page, 'Supermercado este año');
        await see(page, '2 compras · última el 2026-10-11');
        await expect(
            page.locator(
                `${userWidgetCell(widget)} .wm-widget[data-status="ready"]`,
            ),
        ).toBeAttached();
        await expect(page.locator('[data-widget="net-worth"]')).toBeAttached();
        await expect(
            page.locator(`${userWidgetCell(widget)} [role="alert"]`),
        ).toBeHidden();
    });
}

test('keeps a widget that throws to its cell, stores its error, and goes back to a version that works', async ({
    page,
}) => {
    const [user, , widget] = await dashboardWithUserWidget();
    await updateWidget(
        user,
        widget,
        groceriesManifest(),
        crashingWidgetSource(),
    );
    await loginAs(page, user);

    await page.goto('/dashboard');
    await see(page, 'This widget stopped working');
    await expect(page.locator('[data-widget="net-worth"]')).toBeAttached();
    await dontSee(page, 'Supermercado este año');

    await page.waitForTimeout(500);

    expect((await fresh(widget)).last_error.revision).toBe(2);
    expect((await fresh(widget)).last_error.phase).toBe('render');

    await page.locator('[aria-label="Options for Groceries by month"]').click();
    await page
        .getByText('See the error and versions', { exact: true })
        .first()
        .click();
    await see(page, 'Last error');
    await see(page, 'Ask your agent to fix it');
    await see(page, 'Version 2');

    await page
        .locator(
            '[data-testid="user-widget-revision"]:has-text("Version 1") button',
        )
        .click();
    await see(page, 'Go back to version 1?');
    await page
        .locator('[role="alertdialog"] button:has-text("Go back")')
        .click();
    await see(page, 'The widget is back to version 1.');
    await see(page, 'Supermercado este año');
    await dontSee(page, 'This widget stopped working');

    expect((await fresh(widget)).revision).toBe(3);
    expect(
        (
            await row('widget_revisions', {
                widget_definition_id: widget.id,
                number: 3,
            })
        ).restored_from,
    ).toBe(1);
});

test('adds a user widget in edit mode and sizes it among the ones its manifest admits', async ({
    page,
}) => {
    const [user, dashboard] = await dashboardWithUserWidget();
    const budget = await createCompiledWidget(
        user,
        {
            ...groceriesManifest(),
            name: 'Second groceries',
            size: { width: '1/3', height: 'm', allowed_widths: ['1/3', '1/1'] },
        },
        groceriesWidgetSource(),
    );
    await loginAs(page, user);

    await page.goto('/dashboard');
    await see(page, 'Supermercado este año');
    await page.getByText('Edit', { exact: true }).first().click();
    await page.getByText('Add widget', { exact: true }).first().click();
    await page
        .locator('[role="menuitem"]:has-text("Second groceries")')
        .click();
    await expect(
        page.locator(
            `${userWidgetCell(budget)} .wm-widget[data-status="ready"]`,
        ),
    ).toBeAttached();

    const placement = await row('dashboard_widgets', {
        dashboard_id: dashboard.id,
        widget_definition_id: budget.id,
    });
    expect(placement.width).toBe('1/3');

    await page.locator('[aria-label="Resize Second groceries"]').click();
    await see(page, 'Full width');
    await expect(
        page.locator('[role="menuitemradio"]:has-text("Half")'),
    ).toBeHidden();
    await page.locator('[role="menuitemradio"]:has-text("Full width")').click();
    await page.waitForTimeout(500);

    expect((await fresh(placement)).width).toBe('1/1');
});

test('opens in safe mode without user widgets and removes the one at fault', async ({
    page,
}) => {
    const [user, dashboard, widget] = await dashboardWithUserWidget();
    await loginAs(page, user);

    await page.goto('/dashboard?safe=1');
    await see(page, 'Safe mode: your widgets are not loaded');
    await expect(page.locator('[data-widget="net-worth"]')).toBeAttached();
    await expect(page.locator('.wm-widget')).toBeHidden();
    await see(page, 'Not loaded in safe mode.');

    await page
        .locator(
            `${userWidgetCell(widget)} button:has-text("Remove from dashboard")`,
        )
        .click();
    await expect(page.locator(userWidgetCell(widget))).toBeHidden();

    expect(
        await count('dashboard_widgets', {
            dashboard_id: dashboard.id,
            widget_definition_id: notNull,
        }),
    ).toBe(0);

    // With no user widget left there is nothing to keep off.
    await dontSee(page, 'Safe mode: your widgets are not loaded');
    await expect(page.locator('[data-widget="net-worth"]')).toBeAttached();
});

test('leaves safe mode and loads the user widgets', async ({ page }) => {
    const [user] = await dashboardWithUserWidget();
    await loginAs(page, user);

    await page.goto('/dashboard?safe=1');
    await see(page, 'Safe mode: your widgets are not loaded');
    await page.getByText('Load widgets', { exact: true }).first().click();
    await see(page, 'Supermercado este año');
    await dontSee(page, 'Safe mode: your widgets are not loaded');
});

test.describe(() => {
    test.use(iPhoneSE);

    test('fits a phone: user and system widgets full width', async ({
        page,
    }) => {
        const [user] = await dashboardWithUserWidget();
        await loginAs(page, user);

        await page.goto('/dashboard');
        await see(page, 'Supermercado este año');

        const layout = await page.evaluate<Row>(`    (() => {
        const grid = document.querySelector('[data-testid="dashboard-grid"]');
        const main = document.querySelector('[data-slot="sidebar-inset"]');

        return {
            grid: grid.getBoundingClientRect().width,
            cells: [...grid.children].map((cell) => cell.getBoundingClientRect().width),
            overflow: main.scrollWidth - main.clientWidth,
        };
    })()`);

        expect(layout.overflow).toBeLessThanOrEqual(0);
        expect(layout.cells).toHaveLength(2);
        expect([...new Set(layout.cells)]).toEqual([layout.grid]);

        // The menu is only offered while editing, and then without hovering: a
        // phone has no pointer to hover with.
        await expect(
            page.locator('[aria-label="Options for Groceries by month"]'),
        ).toBeHidden();
        await page.getByText('Edit', { exact: true }).first().click();
        await expect(
            page.locator('[aria-label="Options for Groceries by month"]'),
        ).toBeVisible();
    });
});

/**
 * A frameless row of five KPI tiles under a heading: taller than a 16rem row
 * once the tiles stack on a phone.
 */
function kpiRowWidgetSource(): string {
    return `import { useWidgetData } from '@whisper-money/widget-sdk';

export default function KpiRow() {
    const { groceries } = useWidgetData();
    const tiles = ['Ingresos', 'Gastos', 'Ahorro', 'Inversión', 'Compras'];

    return (
        <div className="flex h-full flex-col gap-3">
            <div>
                <h3 className="text-sm font-medium">Resumen del mes</h3>
                <p className="text-xs text-muted-foreground">Lo esencial de un vistazo</p>
            </div>
            <div className="grid grid-cols-2 gap-3">
                {tiles.map((tile) => (
                    <div key={tile} className="flex h-24 flex-col justify-between rounded-xl border bg-card p-4">
                        <span className="text-xs text-muted-foreground">{tile}</span>
                        <span className="text-xl font-semibold tabular-nums">{groceries.data.length}</span>
                    </div>
                ))}
            </div>
        </div>
    );
}`;
}

/** A chart with no height of its own: it takes the cell's. */
function fullHeightChartWidgetSource(): string {
    return `import { useWidgetData } from '@whisper-money/widget-sdk';
import { Bar, BarChart, ResponsiveContainer } from 'recharts';

export default function Purchases() {
    const { groceries } = useWidgetData();
    const rows = groceries.data.map((row) => ({ amount: Math.abs(row.amount) }));

    return (
        <div className="h-full p-4">
            <ResponsiveContainer width="100%" height="100%">
                <BarChart data={rows}>
                    <Bar dataKey="amount" fill="var(--color-chart-1)" />
                </BarChart>
            </ResponsiveContainer>
        </div>
    );
}`;
}

/**
 * The dashboard of dashboardWithUserWidget() with the KPI row (frameless, 1/2
 * and m) and the chart (1/2 and l) added to it.
 */
async function dashboardWithTallWidget() {
    const [user, dashboard] = await dashboardWithUserWidget();

    const kpis = await createCompiledWidget(
        user,
        {
            ...groceriesManifest(),
            name: 'KPI row',
            frame: 'none',
            size: { width: '1/2', height: 'm' },
        },
        kpiRowWidgetSource(),
    );
    const chart = await createCompiledWidget(
        user,
        {
            ...groceriesManifest(),
            name: 'Purchases chart',
            size: { width: '1/2', height: 'l' },
        },
        fullHeightChartWidgetSource(),
    );
    await placeWidget(user, dashboard, kpis);
    await placeWidget(user, dashboard, chart);

    return [user, kpis, chart] as const;
}

/**
 * The height of each widget's cell, whether its content scrolls inside it,
 * and the height of the chart's drawing.
 */
async function widgetCellHeights(page: Page, kpis: Row, chart: Row) {
    return await page.evaluate<Row>(`    (() => {
        const cell = (selector) => document.querySelector(\`[data-testid="dashboard-grid"] > \${selector}\`);
        const kpis = cell('[data-widget="user:${kpis.id}"]');
        const frame = kpis.querySelector('.wm-widget');
        const chart = cell('[data-widget="user:${chart.id}"]');

        return {
            kpis: kpis.getBoundingClientRect().height,
            kpisScroll: frame.scrollHeight - frame.clientHeight,
            chart: chart.getBoundingClientRect().height,
            chartSvg: chart.querySelector('svg.recharts-surface')?.getBoundingClientRect().height ?? 0,
            netWorth: cell('[data-widget="net-worth"]').getBoundingClientRect().height,
        };
    })()`);
}

test.describe(() => {
    test.use(iPhoneSE);

    for (const [name, dark] of Object.entries({ light: false, dark: true })) {
        test(`lets a tall widget grow with its content on a phone, never below its height (${name})`, async ({
            page,
        }) => {
            const [user, kpis, chart] = await dashboardWithTallWidget();
            await loginAs(page, user);

            await page.goto('/dashboard');

            if (dark) {
                await page.emulateMedia({ colorScheme: 'dark' });
            }

            await page.goto('/dashboard');
            await see(page, 'Resumen del mes');
            await expect(
                page.locator(
                    `[data-widget="user:${chart.id}"] svg.recharts-surface`,
                ),
            ).toBeAttached();

            const heights = await widgetCellHeights(page, kpis, chart);

            // 16rem is 256px: the KPI row outgrows it and shows whole, with no
            // scrollbar of its own; the large chart keeps two rows and the gap
            // (33.5rem, 536px) to draw in.
            expect(heights.kpis).toBeGreaterThan(256);
            expect(heights.kpisScroll).toBeLessThanOrEqual(0);
            expect(Math.round(heights.chart)).toEqual(536);
            expect(heights.chartSvg).toBeGreaterThan(400);
            expect(heights.netWorth).toBeGreaterThanOrEqual(256);
        });
    }
});

test("gives the widgets of a wider dashboard's row one height, the tallest one's", async ({
    page,
}) => {
    const [user, kpis, chart] = await dashboardWithTallWidget();
    await loginAs(page, user);

    await page.goto('/dashboard');
    await see(page, 'Resumen del mes');
    await expect(
        page.locator(`[data-widget="user:${chart.id}"] svg.recharts-surface`),
    ).toBeAttached();

    const heights = await widgetCellHeights(page, kpis, chart);

    // The medium KPI row shares its row with the large chart: both are
    // 33.5rem (536px), and the KPI row fits whole in it. The net worth
    // chart and the groceries widget, both medium, keep 16rem (256px).
    expect(Math.round(heights.kpis)).toEqual(536);
    expect(heights.kpisScroll).toBeLessThanOrEqual(0);
    expect(Math.round(heights.chart)).toEqual(536);
    expect(Math.round(heights.netWorth)).toEqual(256);
});

/**
 * A dashboard of the user's with the net worth chart (1/2, m), the groceries
 * widget at the auto height beside it (1/2, a), and a copy of it alone on the
 * next row (1/1, a).
 */
async function dashboardWithAutoHeightWidgets() {
    const user = await createUser({}, 'onboarded');

    const account = await createAccount({ user_id: user.id });
    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        transaction_date: '2026-09-03',
        amount: -4210,
    });

    const dashboard = await createDashboard({ user_id: user.id, name: 'Mine' });
    await update(user, { default_dashboard_id: dashboard.id });
    await createDashboardWidget(
        { dashboard_id: dashboard.id, position: 0, width: '1/2', height: 'm' },
        systemWidget('net-worth'),
    );

    const beside = await createCompiledWidget(
        user,
        { ...groceriesManifest(), size: { width: '1/2', height: 'a' } },
        groceriesWidgetSource(),
    );
    const alone = await createCompiledWidget(
        user,
        {
            ...groceriesManifest(),
            name: 'Groceries alone',
            size: { width: '1/1', height: 'a' },
        },
        groceriesWidgetSource(),
    );
    await placeWidget(user, dashboard, beside);
    await placeWidget(user, dashboard, alone);

    return [user, beside, alone] as const;
}

/**
 * The height of each cell, and of what the widget alone draws in it.
 */
async function autoHeightCells(page: Page, beside: Row, alone: Row) {
    return await page.evaluate<Row>(`    (() => {
        const cell = (selector) => document.querySelector(\`[data-testid="dashboard-grid"] > \${selector}\`);
        const alone = cell('[data-widget="user:${alone.id}"]');
        const frame = alone.querySelector('.wm-widget');

        return {
            netWorth: cell('[data-widget="net-worth"]').getBoundingClientRect().height,
            beside: cell('[data-widget="user:${beside.id}"]').getBoundingClientRect().height,
            alone: alone.getBoundingClientRect().height,
            aloneContent: frame.firstElementChild.getBoundingClientRect().height,
            aloneScroll: frame.scrollHeight - frame.clientHeight,
        };
    })()`);
}

for (const [name, dark] of Object.entries({ light: false, dark: true })) {
    test(`sizes an auto widget to its content, or to the row it shares on a wider dashboard (${name})`, async ({
        page,
    }) => {
        const [user, beside, alone] = await dashboardWithAutoHeightWidgets();
        await loginAs(page, user);

        await page.goto('/dashboard');

        if (dark) {
            await page.emulateMedia({ colorScheme: 'dark' });
        }

        await page.goto('/dashboard');
        await see(page, 'Supermercado este año');
        await expect(
            page.locator(
                `[data-widget="user:${alone.id}"] [data-slot=user-widget][data-status=ready]`,
            ),
        ).toBeAttached();

        const heights = await autoHeightCells(page, beside, alone);

        // Beside the medium net worth chart the short widget stretches to its
        // 16rem (256px); alone in its row it is just as tall as what it draws,
        // its card's border included.
        expect(Math.round(heights.netWorth)).toEqual(256);
        expect(Math.round(heights.beside)).toEqual(256);
        expect(heights.alone).toBeLessThan(200);
        expect(heights.alone - heights.aloneContent).toBeLessThanOrEqual(2);
        expect(heights.aloneScroll).toBeLessThanOrEqual(0);
    });
}

test.describe(() => {
    test.use(iPhoneSE);

    test('sizes an auto widget to its content on a phone', async ({ page }) => {
        const [user, beside, alone] = await dashboardWithAutoHeightWidgets();
        await loginAs(page, user);

        await page.goto('/dashboard');
        await see(page, 'Supermercado este año');
        await expect(
            page.locator(
                `[data-widget="user:${beside.id}"] [data-slot=user-widget][data-status=ready]`,
            ),
        ).toBeAttached();

        const heights = await autoHeightCells(page, beside, alone);

        // On a phone each widget has its row to itself: the medium chart keeps
        // its 16rem, the auto ones take the height of their content.
        expect(heights.netWorth).toBeGreaterThanOrEqual(256);
        expect(heights.beside).toBeLessThan(200);
        expect(Math.round(heights.beside)).toEqual(Math.round(heights.alone));
        expect(heights.alone - heights.aloneContent).toBeLessThanOrEqual(2);
    });
});

/**
 * The Panigale widget the SDK reference's example is written after: the rows
 * of one label through <TransactionList>, descriptions rewritten and the big
 * ones tagged, with a CSV button in its heading.
 */
async function dashboardWithTransactionListWidget(width: string = '1/2') {
    const user = await createUser({ currency_code: 'EUR' }, 'onboarded');

    const account = await createAccount({
        user_id: user.id,
        name: 'Nómina',
        currency_code: 'EUR',
    });
    const category = await createCategory({
        user_id: user.id,
        name: 'Moto',
        icon: 'Car',
        color: 'red',
    });
    const label = await createLabel({ user_id: user.id, name: 'Panigale' });

    for (const [date, description, amount, notes] of [
        ['2026-10-03', 'Pago en Ducati Store', -64900, null],
        ['2026-10-03', 'Pago en Repsol', -3200, null],
        ['2026-10-11', 'Pago en Motoclub', -2500, 'Cuota anual'],
    ]) {
        await attachLabel(
            await createTransaction({
                user_id: user.id,
                account_id: account.id,
                category_id: category.id,
                transaction_date: date,
                description: description,
                amount: amount,
                currency_code: 'EUR',
                notes: notes,
                source: 'manually_created',
            }),
            label,
        );
    }

    // Not the label's: the widget never lists it.
    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        description: 'Mercadona',
        transaction_date: '2026-10-04',
    });

    const dashboard = await createDashboard({ user_id: user.id, name: 'Moto' });
    await update(user, { default_dashboard_id: dashboard.id });

    const widget = await createCompiledWidget(
        user,
        {
            name: 'Panigale · Movimientos',
            size: { width: width, height: 'l' },
            data: {
                tx: {
                    endpoint: 'GET /transactions',
                    params: { label_ids: [label.id] },
                    paginate: 'all',
                },
            },
        },
        `import { Button, TransactionList, useWidgetData, useWidgetEnv, wm } from '@whisper-money/widget-sdk';
import { Download } from 'lucide-react';

export default function Panigale() {
    const { tx } = useWidgetData();
    const { isCompact } = useWidgetEnv();

    return (
        <div className="flex h-full flex-col">
            <div className="flex items-center justify-between gap-2 px-4 py-3">
                <h3 className="text-sm font-medium">Movimientos de la Panigale</h3>
                <Button variant="outline" size="sm" onClick={() => wm.download('panigale', tx.data)}>
                    <Download size={14} />
                    CSV
                </Button>
            </div>
            <TransactionList
                transactions={tx}
                description={(row) => row.description.replace('Pago en ', '')}
                badge={(row) => (row.amount <= -50000 ? 'Compra' : null)}
                hide={isCompact ? ['notes'] : []}
                hiddenLabelId="<label id>"
            />
        </div>
    );
}`.replaceAll('<label id>', label.id),
    );
    await placeWidget(user, dashboard, widget);

    return [user, widget, dashboard] as const;
}

for (const [name, dark] of Object.entries({ light: false, dark: true })) {
    test(`lists transactions in a user widget the way the app does (${name})`, async ({
        page,
    }) => {
        const [user, widget] = await dashboardWithTransactionListWidget();
        await loginAs(page, user);

        await page.goto('/dashboard');

        if (dark) {
            await page.emulateMedia({ colorScheme: 'dark' });
        }

        const cell = userWidgetCell(widget);

        await see(page, 'Movimientos de la Panigale');
        await expect(
            page.locator(`${cell} [data-testid="transaction-list-row"]`),
        ).toHaveCount(3);
        await expect(
            page.locator(`${cell} [data-testid="transaction-day-header"]`),
        ).toHaveCount(2);
        await expect(
            page.locator(`${cell} [data-testid="transaction-list-row-badge"]`),
        ).toHaveCount(1);
        await expect(page.locator(`${cell} [role="alert"]`)).toBeHidden();

        const rows = await page.evaluate<Row>(
            `    [...document.querySelectorAll('${cell} [data-testid="transaction-list-row"]')].map((row) => row.textContent)`,
        );

        // Newest day first; each row with its category and account, the
        // description rewritten, and without the label every row carries.
        expect(rows).toHaveLength(3);
        expect(rows[0]).toContain('Motoclub');
        expect(rows[0]).toContain('Moto');
        expect(rows[0]).toContain('Nómina');
        expect(rows[2]).toContain('Ducati Store');
        expect(rows[2]).toContain('Compra');
        expect(
            rows.join(`
`),
        ).not.toContain('Pago en');
        expect(
            rows.join(`
`),
        ).not.toContain('Panigale');
        expect(
            rows.join(`
`),
        ).not.toContain('Mercadona');
    });
}

test('opens the edit dialog from a widget row and redraws the widget once saved', async ({
    page,
}) => {
    const [user, widget] = await dashboardWithTransactionListWidget();
    const workshop = await createCategory({ user_id: user.id, name: 'Taller' });
    const motoclub = await row('transactions', {
        user_id: user.id,
        description: 'Pago en Motoclub',
    });
    await loginAs(page, user);

    await page.goto('/dashboard');
    const cell = userWidgetCell(widget);

    await expect(
        page.locator(`${cell} [data-testid="transaction-list-row"]`),
    ).toHaveCount(3);
    await page.getByText('Motoclub', { exact: true }).first().click();
    await see(page, 'Edit Transaction');
    // The dialog holds the transaction as the server does, not the
    // widget's rewritten copy of it.
    await expect(page.locator('#description')).toHaveValue('Pago en Motoclub');
    await expect(page.locator('#notes')).toHaveValue('Cuota anual');
    await page.locator('[data-testid="category-select"]').click();
    await page.getByText('Taller', { exact: true }).first().click();
    await page.locator('#notes').fill('Cuota 2027');
    await page.locator('[data-testid="submit-transaction"]').click();
    await dontSee(page, 'Edit Transaction');
    await see(page, 'Cuota 2027');

    const widgetRow =
        await page.evaluate(`    [...document.querySelectorAll('${cell} [data-testid="transaction-list-row"]')]
        .map((row) => row.textContent)
        .find((text) => text.includes('Motoclub'))`);

    expect(widgetRow).toContain('Taller');
    expect(widgetRow).toContain('Cuota 2027');
    expect((await fresh(motoclub)).category_id).toBe(workshop.id);
    expect((await fresh(motoclub)).notes).toBe('Cuota 2027');
});

test('opens nothing from a widget row while the dashboard is edited', async ({
    page,
}) => {
    const [user, widget] = await dashboardWithTransactionListWidget();
    await loginAs(page, user);

    await page.goto('/dashboard');
    const cell = userWidgetCell(widget);

    await expect(
        page.locator(`${cell} [data-testid="transaction-list-row"]`),
    ).toHaveCount(3);
    await page.getByText('Edit', { exact: true }).first().click();
    await page.getByText('Motoclub', { exact: true }).first().click();
    await page.waitForTimeout(1000);
    await dontSee(page, 'Edit Transaction');
});

for (const [name, dark] of Object.entries({ light: false, dark: true })) {
    test(`lists transactions in the app's desktop table when a widget has its room (${name})`, async ({
        page,
    }) => {
        const [user, widget] = await dashboardWithTransactionListWidget('1/1');
        await loginAs(page, user);

        await page.goto('/dashboard');

        if (dark) {
            await page.emulateMedia({ colorScheme: 'dark' });
        }

        const cell = userWidgetCell(widget);

        await see(page, 'Movimientos de la Panigale');
        await expect(
            page.locator(
                `${cell} [data-testid="transaction-list-layout"][data-layout="table"]`,
            ),
        ).toBeAttached();
        await expect(
            page.locator(`${cell} [data-testid="transaction-table-row"]`),
        ).toHaveCount(3);
        await expect(
            page.locator(`${cell} [data-testid="transaction-day-header"]`),
        ).toHaveCount(2);
        await expect(
            page.locator(`${cell} [data-testid="transaction-list-row-badge"]`),
        ).toHaveCount(1);
        await expect(
            page.locator(`${cell} [data-testid="row-category-select"]`),
        ).toHaveCount(3);
        await expect(
            page.locator(`${cell} [data-testid="transaction-list-row"]`),
        ).toBeHidden();

        const rows = await page.evaluate<Row>(
            `    [...document.querySelectorAll('${cell} [data-testid="transaction-table-row"]')].map((row) => row.textContent)`,
        );

        // Newest day first; the description rewritten, the label every row
        // carries left out, and the other transactions of the user not listed.
        expect(rows[0]).toContain('Motoclub');
        expect(rows[0]).toContain('Moto');
        expect(rows[0]).toContain('Nómina');
        expect(rows[2]).toContain('Ducati Store');
        expect(rows[2]).toContain('Compra');
        expect(
            rows.join(`
`),
        ).not.toContain('Pago en');
        expect(
            rows.join(`
`),
        ).not.toContain('Panigale');
        expect(
            rows.join(`
`),
        ).not.toContain('Mercadona');
    });
}

test("picks a category in place in a widget's table, as on /transactions", async ({
    page,
}) => {
    const [user, widget] = await dashboardWithTransactionListWidget('1/1');
    const workshop = await createCategory({ user_id: user.id, name: 'Taller' });
    const motoclub = await row('transactions', {
        user_id: user.id,
        description: 'Pago en Motoclub',
    });
    await loginAs(page, user);

    await page.goto('/dashboard');
    const cell = userWidgetCell(widget);

    await expect(
        page.locator(`${cell} [data-testid="transaction-table-row"]`),
    ).toHaveCount(3);
    // The newest row, Motoclub's.
    await page
        .locator(`${cell} [data-testid="row-category-select"] >> nth=0`)
        .click();
    await page.getByText('Taller', { exact: true }).first().click();
    await page.waitForTimeout(1000);
    await dontSee(page, 'Edit Transaction');

    expect((await fresh(motoclub)).category_id).toBe(workshop.id);
});

test("ticks a widget's rows for the bulk actions bar, and opens the row menu on a right click", async ({
    page,
}) => {
    const [user, widget] = await dashboardWithTransactionListWidget('1/1');
    await loginAs(page, user);

    const cell = userWidgetCell(widget);
    await page.goto('/dashboard');
    await expect(
        page.locator(`${cell} [data-testid="transaction-table-row"]`),
    ).toHaveCount(3);

    // The rows have to be there before anything is ticked: the table loads
    // in a chunk of its own.
    await page.locator(`${cell} [aria-label="Select all"]`).click();
    await expect(
        page.locator('[data-testid="bulk-selected-count"]').getByText('3'),
    ).toBeVisible();
    await expect(page.locator('[aria-label="Selection actions"]')).toHaveCount(
        1,
    );
    await page.locator('[aria-label="Clear selection"]').click();
    await expect(page.locator('[aria-label="Selection actions"]')).toBeHidden();
    await page
        .getByText('Motoclub', { exact: true })
        .first()
        .click({ button: 'right' });
    await see(page, 'Duplicate');
    await see(page, 'Split');
    await page.locator('[role="menuitem"]:has-text("Edit")').click();
    await see(page, 'Edit Transaction');
    // The dialog holds the transaction as the server does, not the
    // widget's rewritten copy of it.
    await expect(page.locator('#description')).toHaveValue('Pago en Motoclub');
});

test.describe(() => {
    test.use(iPhone15);

    test("lists a widget's transactions as the compact list on a phone", async ({
        page,
    }) => {
        const [user, widget] = await dashboardWithTransactionListWidget('1/1');
        await loginAs(page, user);

        await page.goto('/dashboard');
        const cell = userWidgetCell(widget);

        await expect(
            page.locator(
                `${cell} [data-testid="transaction-list-layout"][data-layout="list"]`,
            ),
        ).toBeAttached();
        await expect(
            page.locator(`${cell} [data-testid="transaction-list-row"]`),
        ).toHaveCount(3);
        await expect(
            page.locator(`${cell} [data-testid="transaction-table-row"]`),
        ).toBeHidden();
        await page.getByText('Motoclub', { exact: true }).first().click();
        await see(page, 'Edit Transaction');
        await expect(page.locator('#description')).toHaveValue(
            'Pago en Motoclub',
        );
    });
});

test('keeps one bulk actions bar on a dashboard with two transaction widgets', async ({
    page,
}) => {
    const consoleMessages: string[] = [];
    page.on('console', (message) => {
        // PostHog always says it has no key here.
        if (!message.text().startsWith('[PostHog]')) {
            consoleMessages.push(message.text());
        }
    });

    const [user, first, dashboard] =
        await dashboardWithTransactionListWidget('1/1');
    const second = await createCompiledWidget(
        user,
        {
            name: 'Todos los movimientos',
            size: { width: '1/1', height: 'l' },
            data: { tx: { endpoint: 'GET /transactions', paginate: 'all' } },
        },
        `import { TransactionList, useWidgetData } from '@whisper-money/widget-sdk';

export default function Everything() {
    const { tx } = useWidgetData();

    return <TransactionList transactions={tx} />;
}`,
    );
    await placeWidget(user, dashboard, second);
    await loginAs(page, user);

    const firstCell = userWidgetCell(first);
    const secondCell = userWidgetCell(second);

    await page.goto('/dashboard');
    await expect(
        page.locator(`${firstCell} [data-testid="transaction-table-row"]`),
    ).toHaveCount(3);
    await expect(
        page.locator(`${secondCell} [data-testid="transaction-table-row"]`),
    ).toHaveCount(4);
    await page.locator(`${firstCell} [aria-label="Select all"]`).click();
    await expect(
        page.locator('[data-testid="bulk-selected-count"]').getByText('3'),
    ).toBeVisible();
    // Ticking rows in the other widget drops the first one's.
    await page
        .locator(`${secondCell} [aria-label="Select row"] >> nth=0`)
        .click();
    await expect(page.locator('[aria-label="Selection actions"]')).toHaveCount(
        1,
    );
    await expect(
        page.locator('[data-testid="bulk-selected-count"]').getByText('1'),
    ).toBeVisible();
    await expect(
        page.locator(`${firstCell} [role="checkbox"][data-state="checked"]`),
    ).toHaveCount(0);
    // Nor for a frame: two bars would register their shortcuts twice.
    expect(consoleMessages).toEqual([]);
});

/**
 * A widget that links to an account's page and to a category's transactions
 * with `wm.open()`.
 */
async function dashboardWithLinkingWidget() {
    const user = await createUser({}, 'onboarded');
    const account = await createAccount({ user_id: user.id, name: 'Nómina' });
    const category = await createCategory({
        user_id: user.id,
        name: 'Supermercado',
    });

    const dashboard = await createDashboard({
        user_id: user.id,
        name: 'Links',
    });
    await update(user, { default_dashboard_id: dashboard.id });

    const widget = await createCompiledWidget(
        user,
        groceriesManifest(),
        `import { Button, wm } from '@whisper-money/widget-sdk';

export default function Links() {
    return (
        <div className="flex h-full flex-col gap-2 p-4">
            <Button variant="outline" size="sm" onClick={() => wm.open({ account: '<account id>' })}>Ver la cuenta</Button>
            <p className="cursor-pointer" onClick={() => wm.open({ transactions: { categoryIds: ['<category id>'], dateFrom: '2026-10-01', dateTo: '2026-10-31' } })}>Súper de octubre</p>
        </div>
    );
}`
            .replaceAll('<account id>', account.id)
            .replaceAll('<category id>', category.id),
    );
    await placeWidget(user, dashboard, widget);

    return [user, widget, account, category] as const;
}

test("opens an account and a category's transactions from a click on a widget", async ({
    page,
}) => {
    const [user, , account, category] = await dashboardWithLinkingWidget();
    await loginAs(page, user);

    await page.goto('/dashboard');
    await page.getByText('Ver la cuenta', { exact: true }).first().click();
    await expectPath(page, `/accounts/${account.id}`);

    await page.goto('/dashboard');
    await page.getByText('Súper de octubre', { exact: true }).first().click();
    await expectPath(page, '/transactions');

    const query = decodeURIComponent(
        String(await page.evaluate('window.location.search')),
    );

    expect(query).toContain(`category_ids[]=${category.id}`);
    expect(query).toContain('date_from=2026-10-01');
    expect(query).toContain('date_to=2026-10-31');
});

test('opens nothing from a widget while the dashboard is edited', async ({
    page,
}) => {
    const [user] = await dashboardWithLinkingWidget();
    await loginAs(page, user);

    await page.goto('/dashboard');
    await see(page, 'Ver la cuenta');
    await page.getByText('Edit', { exact: true }).first().click();
    await page.getByText('Ver la cuenta', { exact: true }).first().click();
    await page.waitForTimeout(1000);
    await expectPath(page, '/dashboard');
});

import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import {
    compileWidget,
    config,
    createUser,
    expect,
    fakeCurrencyApi,
    hook,
    iPhoneSE,
    loginAs,
    type Page,
    ROOT,
    type Row,
    see,
    test,
} from '../support';

/**
 * The runtime of user widgets: the compiled fixtures in
 * e2e/assets/widgets drawn on the dashboard grid by <UserWidget>,
 * with the SDK, the error boundary and safe mode. Widget definitions are not
 * stored yet (a follow-up adds them and the data route), so the test mounts
 * them on a page of its own, resources/js/pages/testing/user-widgets.tsx,
 * with their data already resolved.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });
    await fakeCurrencyApi();

    await hook('pages', {
        name: 'user-widgets',
        props: { widgets: userWidgetFixtures() },
    });
});

let widgets: Row[] = [];

/**
 * Every valid fixture compiled once per run, plus one that throws while
 * rendering, with the data each one reads.
 */
function userWidgetFixtures(): Row[] {
    if (widgets.length > 0) {
        return widgets;
    }

    const directory = join(ROOT, 'e2e/assets/widgets');
    const sources = readdirSync(directory)
        .sort()
        .map((file) => [
            file.replace('.tsx', ''),
            readFileSync(join(directory, file), 'utf8'),
        ]);
    sources.push([
        '99-crashes',
        `import { useWidgetData } from '@whisper-money/widget-sdk';

export default function Crashes() {
    const { missing } = useWidgetData();

    return <p>{missing.length}</p>;
}`,
    ]);

    const data = {
        groceries: {
            data: [
                { date: '2026-09-03', amount: -4210 },
                { date: '2026-10-11', amount: -3890 },
            ],
        },
        netWorth: [{ value: 1200000 }, { value: 1250000 }],
        categories: [
            { name: 'Comida', total: 42000 },
            { name: 'Casa', total: 81000 },
        ],
        cashflow: [
            { month: '2026-09', net: 12000 },
            { month: '2026-10', net: -3000 },
        ],
        savings: { saved: 30000, goal: 50000 },
        accounts: [
            { id: 'a1', name: 'Nómina', balance: 250000, currency: 'EUR' },
        ],
        budgets: [
            { name: 'Ocio', spent: 120, limit: 100 },
            { name: 'Super', spent: 50, limit: 100 },
            { name: 'Ropa', spent: 10, limit: 100 },
        ],
        kpis: { income: 300000, expenses: 210000 },
        labels: [
            { name: 'Viajes', total: 900 },
            { name: 'Regalos', total: 300 },
        ],
        rent: {
            data: {
                buckets: [
                    { month: '2026-09', sum: 120000, currency: 'EUR' },
                    { month: '2026-10', sum: 120000, currency: 'EUR' },
                ],
            },
        },
    };
    const widths = [
        '1/2',
        '1/3',
        '1/3',
        '1/2',
        '1/1',
        '1/3',
        '1/3',
        '1/3',
        '1/2',
        '1/2',
        '1/2',
        '1/2',
        '1/3',
    ];

    widgets = sources.map(([id, source], index) => ({
        id,
        js: compileWidget(source),
        data,
        width: widths[index] ?? '1/2',
        height: 'm',
    }));

    return widgets;
}

/** What the page drew, read from the DOM. */
async function userWidgetsLayout(page: Page) {
    return await page.evaluate<Row>(`    (() => {
        const widgets = [...document.querySelectorAll('[data-widget-id]')];
        const main = document.querySelector('[data-slot="sidebar-inset"]');

        return {
            ready: widgets.filter((cell) => cell.querySelector('.wm-widget[data-status="ready"]') && !cell.querySelector('[role="alert"]')).map((cell) => cell.dataset.widgetId),
            failed: widgets.filter((cell) => cell.querySelector('[role="alert"]')).map((cell) => cell.dataset.widgetId),
            collapsed: widgets.filter((cell) => cell.querySelector('.wm-widget').getBoundingClientRect().width < 100).map((cell) => cell.dataset.widgetId),
            overflow: main.scrollWidth - main.clientWidth,
            dark: document.documentElement.classList.contains('dark'),
            cardBrightness: (() => {
                // Colors compute to oklch(); a canvas reads any of them back as RGB.
                const context = document.createElement('canvas').getContext('2d');
                context.fillStyle = getComputedStyle(document.querySelector('.wm-widget')).backgroundColor;
                context.fillRect(0, 0, 1, 1);
                const [r, g, b] = context.getImageData(0, 0, 1, 1).data;

                return (r + g + b) / 3;
            })(),
        };
    })()`);
}

async function userWidgetsUser(): Promise<Row> {
    return await createUser({}, 'onboarded');
}

for (const [name, dark] of Object.entries({ light: false, dark: true })) {
    test(`draws every compiled widget in light and dark mode, and isolates the one that throws (${name})`, async ({
        page,
    }) => {
        await loginAs(page, await userWidgetsUser());

        await page.goto('/testing/user-widgets');

        if (dark) {
            await page.emulateMedia({ colorScheme: 'dark' });
        }

        await see(page, 'Supermercado por mes');
        await see(page, 'Exportar flujo');
        await see(page, 'This widget stopped working');
        await see(page, 'Presupuestos');

        const layout = await userWidgetsLayout(page);

        expect(layout.ready).toHaveLength(13);
        expect(layout.failed).toEqual(['99-crashes']);
        expect(layout.collapsed).toEqual([]);
        expect(layout.overflow).toBeLessThanOrEqual(0);
        expect(layout.dark).toBe(dark);
        expect(layout.cardBrightness < 128).toBe(dark);

        // A widget's own state still works next to the one that failed.
        await page.getByText('Ver todos', { exact: true }).first().click();
        await see(page, 'Ropa');
    });
}

test.describe(() => {
    test.use(iPhoneSE);

    test('fits a phone: every widget full width', async ({ page }) => {
        await loginAs(page, await userWidgetsUser());

        await page.goto('/testing/user-widgets');
        await see(page, 'Supermercado por mes');

        const layout = await userWidgetsLayout(page);
        const widths = await page.evaluate<number[]>(
            "    [...document.querySelectorAll('.wm-widget')].map((widget) => Math.round(widget.getBoundingClientRect().width))",
        );

        expect(layout.ready).toHaveLength(13);
        expect(layout.overflow).toBeLessThanOrEqual(0);
        expect([...new Set<number>(widths)]).toHaveLength(1);
    });
});

test('opens in safe mode by itself when the last load never finished', async ({
    page,
}) => {
    const user = await userWidgetsUser();
    await loginAs(page, user);

    await page.goto('/testing/user-widgets');
    await see(page, 'Supermercado por mes');

    // What a tab that froze while drawing its widgets leaves behind: the
    // user, then that tab's id.
    await page.evaluate(
        `localStorage.setItem('wm:user-widgets-loading', '${user.id}:frozen-tab')`,
    );

    await page.goto('/testing/user-widgets');
    await see(page, 'Safe mode: your widgets are not loaded');
    await expect(page.locator('.wm-widget')).toBeHidden();
    await page.getByText('Load widgets', { exact: true }).first().click();
    await see(page, 'Supermercado por mes');
});

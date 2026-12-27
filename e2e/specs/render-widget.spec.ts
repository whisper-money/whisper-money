import { writeFileSync } from 'node:fs';
import {
    callTool,
    config,
    createAccount,
    createCompiledWidget,
    createTransaction,
    createUser,
    createWidgetDefinition,
    expect,
    fakeCurrencyApi,
    type Row,
    test,
} from '../support';

/**
 * render_widget for real: the widget preview bundle drawn by headless
 * Chromium (scripts/render-widget.mjs), so what the agent is told about its
 * widget is what a browser actually laid out. It asks over /mcp, as an agent
 * does, so that the backend under test draws it. It lives here
 * because this is the CI job with Playwright's Chromium and the built assets.
 * The tool's own rules (whose widget, error paths) are in rust/tests.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });
    await fakeCurrencyApi();
});

async function renderWidgetForReal(
    user: Row,
    widget: Row,
    options: Row = {},
): Promise<Row> {
    return await callTool(user, 'render_widget', {
        widget_id: widget.id,
        ...options,
    });
}

async function renderedWidget(
    user: Row,
    source: string,
    width: string = '1/2',
    height: string = 'm',
): Promise<Row> {
    return await createCompiledWidget(
        user,
        {
            name: 'Supermercado por mes',
            size: {
                width: width,
                height: height,
                allowed_widths: ['1/3', '1/2', '1/1'],
            },
            data: {
                groceries: {
                    endpoint: 'GET /transactions',
                    params: { from: '2026-01-01' },
                    paginate: 'all',
                },
            },
        },
        source,
    );
}

async function userWithGroceries(): Promise<Row> {
    const user = await createUser({}, 'onboarded');
    const account = await createAccount({ user_id: user.id });

    for (const [date, amount] of Object.entries({
        '2026-08-03': -4210,
        '2026-09-11': -3890,
        '2026-10-02': -5120,
    })) {
        await createTransaction({
            user_id: user.id,
            account_id: account.id,
            transaction_date: date,
            amount: amount,
        });
    }

    return user;
}

/** A bar chart of the groceries by month; $dataKey is what its bars read. */
function groceriesChartSource(dataKey: string = 'total'): string {
    return `import { useWidgetData } from '@whisper-money/widget-sdk';
import { Bar, BarChart, ResponsiveContainer, XAxis } from 'recharts';

export default function Groceries() {
    const { groceries } = useWidgetData();
    const totals = new Map();

    for (const row of groceries.data) {
        const month = row.transaction_date.slice(0, 7);
        totals.set(month, (totals.get(month) ?? 0) + Math.abs(row.amount));
    }

    const months = [...totals.entries()].sort().map(([month, total]) => ({ month, total }));

    return (
        <div className="flex h-full flex-col gap-2 p-4">
            <h3 className="text-sm font-medium text-muted-foreground">Supermercado por mes</h3>
            <div className="min-h-0 flex-1">
                <ResponsiveContainer width="100%" height="100%">
                    <BarChart data={months}>
                        <XAxis dataKey="month" tickLine={false} axisLine={false} />
                        <Bar dataKey="${dataKey}" fill="var(--color-chart-1)" />
                    </BarChart>
                </ResponsiveContainer>
            </div>
        </div>
    );
}`;
}

test("draws a chart widget with the user's data in its desktop cell and on a phone", async () => {
    const user = await userWithGroceries();
    const widget = await renderedWidget(user, groceriesChartSource());

    const json = await renderWidgetForReal(user, widget);
    const { desktop: desktop, phone: phone } = json.renders;

    expect(json.rendered).toBe(true);
    expect(desktop.status).toBe('ready');
    expect(desktop.size).toMatchObject({
        width: '1/2',
        height: 'm',
        width_px: 604,
        height_px: 256,
    });
    expect(desktop.errors).toEqual([]);
    expect(desktop.html).toContain('Supermercado por mes');
    expect(desktop.html).toContain('recharts-bar-rectangle');
    expect(desktop.html).toContain('2026-08');
    expect(desktop.html).toContain('2026-10');
    expect(desktop.html).not.toMatch(/ d="M[^"]{80,}"/);
    expect(desktop.diagnostics).toEqual([]);
    expect(phone.status).toBe('ready');
    expect(phone.size).toMatchObject({
        width_px: 342,
        height_px: null,
        min_height_px: 256,
    });
    expect(phone.size.content_height_px).toBeGreaterThan(200);
    expect(phone.html).toContain('recharts-bar-rectangle');
    expect(phone.diagnostics).toEqual([]);
});

test('says when a chart draws no series', async () => {
    const user = await userWithGroceries();
    const widget = await renderedWidget(
        user,
        groceriesChartSource(/* dataKey */ 'amount'),
    );

    const json = await renderWidgetForReal(user, widget, { theme: 'dark' });

    expect(json.rendered).toBe(true);
    expect(
        json.renders.desktop.diagnostics.map((row: Row) => row.kind),
    ).toContain('chart_empty');
    expect(
        json.renders.phone.diagnostics.map((row: Row) => row.kind),
    ).toContain('chart_empty');
});

test('says when a chart has no height to draw in', async () => {
    const user = await userWithGroceries();
    const widget = await renderedWidget(
        user,
        groceriesChartSource().replaceAll(
            '<div className="min-h-0 flex-1">',
            '<div>',
        ),
    );

    const json = await renderWidgetForReal(user, widget, { device: 'desktop' });

    expect(Object.keys(json.renders)).toEqual(['desktop']);
    expect(
        json.renders.desktop.diagnostics.map((row: Row) => row.kind),
    ).toContain('chart_no_size');
});

test('reports text cut short and content the cell clips', async () => {
    const user = await userWithGroceries();
    const widget = await renderedWidget(
        user,
        `export default function Crowded() {
    return (
        <div className="flex flex-col gap-2 p-4">
            <p className="truncate text-sm">Una descripción demasiado larga para una celda de un tercio del dashboard</p>
            {Array.from({ length: 12 }, (_, index) => (
                <p key={index} className="text-2xl">Fila {index}</p>
            ))}
        </div>
    );
}`,
        '1/3',
    );

    const json = await renderWidgetForReal(user, widget);
    const desktop = json.renders.desktop.diagnostics.map(
        (row: Row) => row.kind,
    );
    const phone = json.renders.phone.diagnostics.map((row: Row) => row.kind);

    expect(json.renders.desktop.size.width_px).toBe(395);
    expect(desktop).toContain('text_truncated');
    expect(desktop).toContain('cell_overflow');
    expect(desktop).toContain('clipped_by_cell');
    expect(phone).toContain('text_truncated');
    expect(phone).not.toContain('cell_overflow');
    expect(phone).not.toContain('clipped_by_cell');
    expect(json.renders.phone.size.content_height_px).toBeGreaterThan(256);
});

test('says when a widget that fits the desktop is too wide for the phone', async () => {
    const user = await userWithGroceries();
    const widget = await renderedWidget(
        user,
        `export default function Tiles() {
    return (
        <div className="flex h-full gap-4 p-4">
            {['Agosto', 'Septiembre', 'Octubre'].map((month) => (
                <div key={month} className="w-32 shrink-0 rounded-md bg-muted p-2 text-sm">{month}</div>
            ))}
        </div>
    );
}`,
        '1/2',
        'a',
    );

    const json = await renderWidgetForReal(user, widget);
    const phone = json.renders.phone.diagnostics;

    expect(json.renders.desktop.diagnostics).toEqual([]);
    expect(phone.map((row: Row) => row.kind)).toContain('too_wide');
    expect(
        phone
            .map((row: Row) => row.element)
            .filter(Boolean)
            .join(' '),
    ).toContain('Octubre');
    expect(json.next).toContain('On the phone');
});

test('draws a responsive widget clean on both, compact only on the phone', async () => {
    const user = await userWithGroceries();
    const widget = await renderedWidget(
        user,
        `import { useWidgetEnv } from '@whisper-money/widget-sdk';

export default function Responsive() {
    const { isCompact } = useWidgetEnv();

    return (
        <div className="flex h-full flex-col gap-4 p-4 @xl:flex-row">
            <p className="text-sm">compact: {isCompact ? 'yes' : 'no'}</p>
            {['Agosto', 'Septiembre', 'Octubre'].map((month) => (
                <div key={month} className="min-w-0 flex-1 rounded-md bg-muted p-2 text-sm">{month}</div>
            ))}
        </div>
    );
}`,
        '1/2',
        'a',
    );

    const json = await renderWidgetForReal(user, widget);

    expect(json.renders.desktop.diagnostics).toEqual([]);
    expect(json.renders.phone.diagnostics).toEqual([]);
    expect(json.renders.desktop.html).toContain('compact: no');
    expect(json.renders.phone.html).toContain('compact: yes');
    expect(json.next).toContain('No layout problems found on desktop or phone');
});

test('answers with the error a widget throws while rendering', async () => {
    const user = await userWithGroceries();
    const widget = await renderedWidget(
        user,
        `import { useWidgetData } from '@whisper-money/widget-sdk';

export default function Crashes() {
    const { missing } = useWidgetData();

    return <p>{missing.length}</p>;
}`,
    );

    const json = await renderWidgetForReal(user, widget);

    expect(json.rendered).toBe(false);

    for (const render of Object.values<Row>(json.renders)) {
        expect(render.status).toBe('crashed');
        expect(render.errors[0].phase).toBe('render');
        expect(render.errors[0].message).toContain('length');
    }
});

test('refuses every request but the page itself, local files included', async () => {
    // The validator refuses <img> and any URL at save time; this is the
    // browser's own wall, so the widget is stored already compiled, as if
    // something had slipped past it. The image is a real one on this disk:
    // only the route can stop it loading.
    const image = test.info().outputPath('local.png');
    writeFileSync(
        image,
        Buffer.from(
            'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=',
            'base64',
        ),
    );
    const user = await userWithGroceries();
    const widget = await createWidgetDefinition({
        user_id: user.id,
        compiled_js: `import{useState as s}from"react";import{jsx as e,jsxs as x}from"react/jsx-runtime";function t(){const[r,u]=s("pending");return x("div",{children:[e("img",{src:${JSON.stringify(`file://${image}`)},onLoad:()=>u("loaded"),onError:()=>u("refused")}),e("p",{children:"local file: "+r})]})}export{t as default};`,
    });

    const json = await renderWidgetForReal(user, widget);

    for (const render of Object.values<Row>(json.renders)) {
        expect(render.status).toBe('ready');
        expect(render.html).toContain('local file: refused');
        expect(render.html).not.toContain('local file: loaded');
    }
});

/**
 * A widget whose detail Dialog loads its history (lazy data) from an effect
 * and draws it in a chart on its default tab, beside a settings tab. Its
 * dialogs start closed, and it never opens them on its own.
 */
async function widgetWithHistoryDialog(user: Row): Promise<Row> {
    return await createCompiledWidget(
        user,
        {
            name: 'Supermercado',
            size: { width: '1/3', height: 'm', allowed_widths: ['1/3', '1/2'] },
            data: {
                groceries: {
                    endpoint: 'GET /transactions',
                    params: { from: '2026-10-01' },
                    paginate: 'all',
                },
                history: {
                    endpoint: 'GET /transactions',
                    params: { from: '2026-01-01' },
                    paginate: 'all',
                    lazy: true,
                },
            },
        },
        `import { Button, Dialog, Tabs, TabsContent, useLazyWidgetData, useWidgetData } from '@whisper-money/widget-sdk';
import { useEffect, useState } from 'react';
import { Bar, BarChart, ResponsiveContainer, XAxis } from 'recharts';

function History() {
    const history = useLazyWidgetData('history');

    useEffect(() => {
        history.load();
    }, []);

    if (history.status !== 'success') {
        return <div className="h-64 animate-pulse bg-muted">history: {history.status}</div>;
    }

    const totals = new Map();

    for (const row of history.data.data) {
        const month = row.transaction_date.slice(0, 7);
        totals.set(month, (totals.get(month) ?? 0) + Math.abs(row.amount));
    }

    const months = [...totals.entries()].sort().map(([month, total]) => ({ month, total }));

    return (
        <div className="h-64">
            <ResponsiveContainer width="100%" height="100%">
                <BarChart data={months}>
                    <XAxis dataKey="month" tickLine={false} axisLine={false} />
                    <Bar dataKey="total" fill="var(--color-chart-1)" />
                </BarChart>
            </ResponsiveContainer>
        </div>
    );
}

export default function Groceries() {
    const { groceries } = useWidgetData();
    const [open, setOpen] = useState(false);
    const [settingsOpen, setSettingsOpen] = useState(false);
    const [tab, setTab] = useState('history');

    return (
        <div className="flex h-full flex-col gap-2 p-4">
            <h3 className="text-sm font-medium text-muted-foreground">Supermercado</h3>
            <p className="text-sm">Este mes: {groceries.data.length}</p>
            <Button variant="outline" size="sm" onClick={() => setOpen(true)}>Ver más</Button>
            <Dialog open={open} onOpenChange={setOpen} title="Historial del súper" size="lg">
                <Tabs tabs={[{ value: 'history', label: 'Historial' }, { value: 'notes', label: 'Notas' }]} value={tab} onValueChange={setTab}>
                    <TabsContent value="history"><History /></TabsContent>
                    <TabsContent value="notes"><p>Notas del súper</p></TabsContent>
                </Tabs>
            </Dialog>
            <Dialog open={settingsOpen} onOpenChange={setSettingsOpen} title="Ajustes" size="sm">
                <p>Objetivo mensual</p>
            </Dialog>
        </div>
    );
}`,
    );
}

test('draws the cell alone by default, its dialogs closed', async () => {
    const user = await userWithGroceries();
    const widget = await widgetWithHistoryDialog(user);

    const json = await renderWidgetForReal(user, widget);

    for (const render of Object.values<Row>(json.renders)) {
        expect(render.status).toBe('ready');
        expect(render).not.toHaveProperty('dialogs');
        expect(render.html).toContain('Este mes: 1');
        expect(render.html).not.toContain('Historial del súper');
    }
});

test('draws every dialog open at its real size with open_dialogs, its lazy data loaded, the cell unchanged', async () => {
    const user = await userWithGroceries();
    const widget = await widgetWithHistoryDialog(user);

    const closed = await renderWidgetForReal(user, widget, {
        device: 'desktop',
    });
    const json = await renderWidgetForReal(user, widget, {
        open_dialogs: true,
    });
    const { desktop: desktop, phone: phone } = json.renders;

    // The cell is drawn as without it: no overlay, no dialog inside it.
    expect(json.rendered).toBe(true);
    expect(desktop.html).toBe(closed.renders.desktop.html);
    expect(desktop.diagnostics).toEqual(closed.renders.desktop.diagnostics);

    expect(desktop.dialogs.status).toBe('ready');
    expect(desktop.dialogs.errors).toEqual([]);
    expect(desktop.dialogs.drawn.map((row: Row) => row.title)).toEqual([
        'Historial del súper',
        'Ajustes',
    ]);
    expect(desktop.dialogs.drawn.map((row: Row) => row.size)).toEqual([
        'lg',
        'sm',
    ]);
    expect(desktop.dialogs.drawn.map((row: Row) => row.drawn_as)).toEqual([
        'dialog',
        'dialog',
    ]);

    const [history, settings] = desktop.dialogs.drawn;

    // A centred dialog at its width (lg is 48rem, sm 24rem) on a desktop screen.
    expect(history.width_px).toBe(768);
    expect(settings.width_px).toBe(384);
    expect(history.html).toContain('recharts-bar-rectangle');
    expect(history.html).toContain('2026-08');
    expect(history.html).toContain('2026-10');
    expect(history.html).not.toContain('history: loading');
    expect(history.html).not.toContain('Notas del súper');
    expect(history.html_truncated).toBe(false);
    expect(history.diagnostics).toEqual([]);
    expect(settings.html).toContain('Objetivo mensual');

    // On the phone, each one is the bottom drawer, as wide as the screen.
    expect(phone.dialogs.status).toBe('ready');
    expect(phone.dialogs.drawn.map((row: Row) => row.title)).toEqual([
        'Historial del súper',
        'Ajustes',
    ]);
    expect(phone.dialogs.drawn[0].width_px).toBe(390);
    expect(phone.dialogs.drawn.map((row: Row) => row.drawn_as)).toEqual([
        'drawer',
        'drawer',
    ]);
    expect(phone.dialogs.drawn[0].html).toContain('recharts-bar-rectangle');
    expect(phone.dialogs.drawn[0].html).toContain('2026-08');
    expect(phone.dialogs.drawn[0].html).toContain('2026-10');
    expect(phone.dialogs.drawn[0].html_truncated).toBe(false);
    expect(phone.dialogs.drawn[0].diagnostics).toEqual([]);
    expect(json.next).toContain("Read each dialog's html too");
});

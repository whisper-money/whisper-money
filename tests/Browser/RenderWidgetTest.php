<?php

declare(strict_types=1);

use App\Enums\WidgetOrigin;
use App\Models\Account;
use App\Models\Transaction;
use App\Models\User;
use App\Models\WidgetDefinition;
use App\Services\Widgets\WidgetDefinitionService;

/**
 * render_widget for real: the widget preview bundle drawn by headless
 * Chromium (scripts/render-widget.mjs), so what the agent is told about its
 * widget is what a browser actually laid out. It asks over /mcp, as an agent
 * does, so that the backend under test draws it. Lives in the Browser suite
 * because that is the CI job with Playwright's Chromium and the built assets.
 * The tool's own rules (whose widget, error paths) are in
 * tests/Feature/Mcp/McpRenderWidgetTest.php with the browser faked.
 */
beforeEach(function (): void {
    config(['subscriptions.enabled' => false]);
    fakeCurrencyApi();
});

/**
 * @param  array<string, mixed>  $arguments
 * @return array<string, mixed>
 */
function renderWidgetForReal(User $user, WidgetDefinition $widget, array $arguments = []): array
{
    $token = $user->createToken('mcp', ['mcp:read'])->plainTextToken;

    $result = test()->withToken($token)
        ->postJson('/mcp', [
            'jsonrpc' => '2.0',
            'id' => 1,
            'method' => 'tools/call',
            'params' => ['name' => 'render_widget', 'arguments' => ['widget_id' => $widget->id, ...$arguments]],
        ])
        ->assertOk()
        ->json('result');

    return json_decode($result['content'][0]['text'], true, flags: JSON_THROW_ON_ERROR);
}

function renderedWidget(User $user, string $source, string $width = '1/2', string $height = 'm'): WidgetDefinition
{
    return app(WidgetDefinitionService::class)->create($user, [
        'name' => 'Supermercado por mes',
        'size' => ['width' => $width, 'height' => $height, 'allowed_widths' => ['1/3', '1/2', '1/1']],
        'data' => [
            'groceries' => ['endpoint' => 'GET /transactions', 'params' => ['from' => '2026-01-01'], 'paginate' => 'all'],
        ],
    ], $source, WidgetOrigin::Mcp);
}

function userWithGroceries(): User
{
    $user = User::factory()->onboarded()->create();
    $account = Account::factory()->create(['user_id' => $user->id]);

    foreach (['2026-08-03' => -4210, '2026-09-11' => -3890, '2026-10-02' => -5120] as $date => $amount) {
        Transaction::factory()->create(['user_id' => $user->id, 'account_id' => $account->id, 'transaction_date' => $date, 'amount' => $amount]);
    }

    return $user;
}

/** A bar chart of the groceries by month; $dataKey is what its bars read. */
function groceriesChartSource(string $dataKey = 'total'): string
{
    return <<<TSX
        import { useWidgetData } from '@whisper-money/widget-sdk';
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
                                <Bar dataKey="{$dataKey}" fill="var(--color-chart-1)" />
                            </BarChart>
                        </ResponsiveContainer>
                    </div>
                </div>
            );
        }
        TSX;
}

it('draws a chart widget with the user\'s data in its desktop cell and on a phone', function () {
    $user = userWithGroceries();
    $widget = renderedWidget($user, groceriesChartSource());

    $json = renderWidgetForReal($user, $widget);
    ['desktop' => $desktop, 'phone' => $phone] = $json['renders'];

    expect($json['rendered'])->toBeTrue()
        ->and($desktop['status'])->toBe('ready')
        ->and($desktop['size'])->toMatchArray(['width' => '1/2', 'height' => 'm', 'width_px' => 604, 'height_px' => 256])
        ->and($desktop['errors'])->toBe([])
        ->and($desktop['html'])->toContain('Supermercado por mes')
        ->and($desktop['html'])->toContain('recharts-bar-rectangle')
        // Its three months, as the axis ticks show them.
        ->and($desktop['html'])->toContain('2026-08')
        ->and($desktop['html'])->toContain('2026-10')
        // Long geometry is left out; the browser's business.
        ->and($desktop['html'])->not->toMatch('/ d="M[^"]{80,}"/')
        ->and($desktop['diagnostics'])->toBe([])
        // On the phone the cell has only a minimum height, and the chart
        // that fills it with h-full still gets one, as on the dashboard.
        ->and($phone['status'])->toBe('ready')
        ->and($phone['size'])->toMatchArray(['width_px' => 342, 'height_px' => null, 'min_height_px' => 256])
        ->and($phone['size']['content_height_px'])->toBeGreaterThan(200)
        ->and($phone['html'])->toContain('recharts-bar-rectangle')
        ->and($phone['diagnostics'])->toBe([]);
});

it('says when a chart draws no series', function () {
    $user = userWithGroceries();
    $widget = renderedWidget($user, groceriesChartSource(dataKey: 'amount'));

    $json = renderWidgetForReal($user, $widget, ['theme' => 'dark']);

    expect($json['rendered'])->toBeTrue()
        ->and(array_column($json['renders']['desktop']['diagnostics'], 'kind'))->toContain('chart_empty')
        ->and(array_column($json['renders']['phone']['diagnostics'], 'kind'))->toContain('chart_empty');
});

it('says when a chart has no height to draw in', function () {
    $user = userWithGroceries();
    $widget = renderedWidget($user, str_replace('<div className="min-h-0 flex-1">', '<div>', groceriesChartSource()));

    $json = renderWidgetForReal($user, $widget, ['device' => 'desktop']);

    expect(array_keys($json['renders']))->toBe(['desktop'])
        ->and(array_column($json['renders']['desktop']['diagnostics'], 'kind'))->toContain('chart_no_size');
});

it('reports text cut short and content the cell clips', function () {
    $user = userWithGroceries();
    $widget = renderedWidget($user, <<<'TSX'
        export default function Crowded() {
            return (
                <div className="flex flex-col gap-2 p-4">
                    <p className="truncate text-sm">Una descripción demasiado larga para una celda de un tercio del dashboard</p>
                    {Array.from({ length: 12 }, (_, index) => (
                        <p key={index} className="text-2xl">Fila {index}</p>
                    ))}
                </div>
            );
        }
        TSX, width: '1/3');

    $json = renderWidgetForReal($user, $widget);
    $desktop = array_column($json['renders']['desktop']['diagnostics'], 'kind');
    $phone = array_column($json['renders']['phone']['diagnostics'], 'kind');

    expect($json['renders']['desktop']['size']['width_px'])->toBe(395)
        ->and($desktop)->toContain('text_truncated', 'cell_overflow', 'clipped_by_cell')
        // The phone's cell grows with the rows instead of cutting them.
        ->and($phone)->toContain('text_truncated')
        ->not->toContain('cell_overflow', 'clipped_by_cell')
        ->and($json['renders']['phone']['size']['content_height_px'])->toBeGreaterThan(256);
});

it('says when a widget that fits the desktop is too wide for the phone', function () {
    $user = userWithGroceries();
    $widget = renderedWidget($user, <<<'TSX'
        export default function Tiles() {
            return (
                <div className="flex h-full gap-4 p-4">
                    {['Agosto', 'Septiembre', 'Octubre'].map((month) => (
                        <div key={month} className="w-32 shrink-0 rounded-md bg-muted p-2 text-sm">{month}</div>
                    ))}
                </div>
            );
        }
        TSX, height: 'a');

    $json = renderWidgetForReal($user, $widget);
    $phone = $json['renders']['phone']['diagnostics'];

    expect($json['renders']['desktop']['diagnostics'])->toBe([])
        ->and(array_column($phone, 'kind'))->toContain('too_wide')
        ->and(collect($phone)->pluck('element')->filter()->implode(' '))->toContain('Octubre')
        ->and($json['next'])->toContain('On the phone');
});

it('draws a responsive widget clean on both, compact only on the phone', function () {
    $user = userWithGroceries();
    $widget = renderedWidget($user, <<<'TSX'
        import { useWidgetEnv } from '@whisper-money/widget-sdk';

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
        }
        TSX, height: 'a');

    $json = renderWidgetForReal($user, $widget);

    expect($json['renders']['desktop']['diagnostics'])->toBe([])
        ->and($json['renders']['phone']['diagnostics'])->toBe([])
        ->and($json['renders']['desktop']['html'])->toContain('compact: no')
        ->and($json['renders']['phone']['html'])->toContain('compact: yes')
        ->and($json['next'])->toContain('No layout problems found on desktop or phone');
});

it('answers with the error a widget throws while rendering', function () {
    $user = userWithGroceries();
    $widget = renderedWidget($user, <<<'TSX'
        import { useWidgetData } from '@whisper-money/widget-sdk';

        export default function Crashes() {
            const { missing } = useWidgetData();

            return <p>{missing.length}</p>;
        }
        TSX);

    $json = renderWidgetForReal($user, $widget);

    expect($json['rendered'])->toBeFalse();

    foreach ($json['renders'] as $render) {
        expect($render['status'])->toBe('crashed')
            ->and($render['errors'][0]['phase'])->toBe('render')
            ->and($render['errors'][0]['message'])->toContain('length');
    }
});

it('refuses every request but the page itself, local files included', function () {
    // The validator refuses <img> and any URL at save time; this is the
    // browser's own wall, so the widget is stored already compiled, as if
    // something had slipped past it. The image is a real one on this disk:
    // only the route can stop it loading.
    $image = tempnam(sys_get_temp_dir(), 'wm-local-').'.png';
    file_put_contents($image, base64_decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII='));
    $user = userWithGroceries();
    $widget = WidgetDefinition::factory()->for($user)->create([
        'compiled_js' => 'import{useState as s}from"react";import{jsx as e,jsxs as x}from"react/jsx-runtime";'
            .'function t(){const[r,u]=s("pending");return x("div",{children:['
            .'e("img",{src:'.json_encode('file://'.$image).',onLoad:()=>u("loaded"),onError:()=>u("refused")}),'
            .'e("p",{children:"local file: "+r})]})}export{t as default};',
    ]);

    try {
        $json = renderWidgetForReal($user, $widget);
    } finally {
        @unlink($image);
    }

    foreach ($json['renders'] as $render) {
        expect($render['status'])->toBe('ready')
            ->and($render['html'])->toContain('local file: refused')
            ->not->toContain('local file: loaded');
    }
});

/**
 * A widget whose detail Dialog loads its history (lazy data) from an effect
 * and draws it in a chart on its default tab, beside a settings tab. Its
 * dialogs start closed, and it never opens them on its own.
 */
function widgetWithHistoryDialog(User $user): WidgetDefinition
{
    return app(WidgetDefinitionService::class)->create($user, [
        'name' => 'Supermercado',
        'size' => ['width' => '1/3', 'height' => 'm', 'allowed_widths' => ['1/3', '1/2']],
        'data' => [
            'groceries' => ['endpoint' => 'GET /transactions', 'params' => ['from' => '2026-10-01'], 'paginate' => 'all'],
            'history' => ['endpoint' => 'GET /transactions', 'params' => ['from' => '2026-01-01'], 'paginate' => 'all', 'lazy' => true],
        ],
    ], <<<'TSX'
        import { Button, Dialog, Tabs, TabsContent, useLazyWidgetData, useWidgetData } from '@whisper-money/widget-sdk';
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
        }
        TSX, WidgetOrigin::Mcp);
}

it('draws the cell alone by default, its dialogs closed', function () {
    $user = userWithGroceries();
    $widget = widgetWithHistoryDialog($user);

    $json = renderWidgetForReal($user, $widget);

    foreach ($json['renders'] as $render) {
        expect($render['status'])->toBe('ready')
            ->and($render)->not->toHaveKey('dialogs')
            ->and($render['html'])->toContain('Este mes: 1')
            ->not->toContain('Historial del súper');
    }
});

it('draws every dialog open at its real size with open_dialogs, its lazy data loaded, the cell unchanged', function () {
    $user = userWithGroceries();
    $widget = widgetWithHistoryDialog($user);

    $closed = renderWidgetForReal($user, $widget, ['device' => 'desktop']);
    $json = renderWidgetForReal($user, $widget, ['open_dialogs' => true]);
    ['desktop' => $desktop, 'phone' => $phone] = $json['renders'];

    // The cell is drawn as without it: no overlay, no dialog inside it.
    expect($json['rendered'])->toBeTrue()
        ->and($desktop['html'])->toBe($closed['renders']['desktop']['html'])
        ->and($desktop['diagnostics'])->toBe($closed['renders']['desktop']['diagnostics']);

    expect($desktop['dialogs']['status'])->toBe('ready')
        ->and($desktop['dialogs']['errors'])->toBe([])
        ->and(array_column($desktop['dialogs']['drawn'], 'title'))->toBe(['Historial del súper', 'Ajustes'])
        ->and(array_column($desktop['dialogs']['drawn'], 'size'))->toBe(['lg', 'sm'])
        ->and(array_column($desktop['dialogs']['drawn'], 'drawn_as'))->toBe(['dialog', 'dialog']);

    [$history, $settings] = $desktop['dialogs']['drawn'];

    // A centred dialog at its width (lg is 48rem, sm 24rem) on a desktop screen.
    expect($history['width_px'])->toBe(768)
        ->and($settings['width_px'])->toBe(384)
        // The history its effect loaded, in a chart, on the default tab.
        ->and($history['html'])->toContain('recharts-bar-rectangle', '2026-08', '2026-10')
        ->not->toContain('history: loading', 'Notas del súper')
        ->and($history['html_truncated'])->toBeFalse()
        ->and($history['diagnostics'])->toBe([])
        ->and($settings['html'])->toContain('Objetivo mensual');

    // On the phone, each one is the bottom drawer, as wide as the screen.
    expect($phone['dialogs']['status'])->toBe('ready')
        ->and(array_column($phone['dialogs']['drawn'], 'title'))->toBe(['Historial del súper', 'Ajustes'])
        ->and($phone['dialogs']['drawn'][0]['width_px'])->toBe(390)
        ->and(array_column($phone['dialogs']['drawn'], 'drawn_as'))->toBe(['drawer', 'drawer'])
        ->and($phone['dialogs']['drawn'][0]['html'])->toContain('recharts-bar-rectangle', '2026-08', '2026-10')
        ->and($phone['dialogs']['drawn'][0]['html_truncated'])->toBeFalse()
        ->and($phone['dialogs']['drawn'][0]['diagnostics'])->toBe([])
        ->and($json['next'])->toContain('Read each dialog\'s html too');
});

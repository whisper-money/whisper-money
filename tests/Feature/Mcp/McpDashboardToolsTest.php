<?php

use App\Enums\WidgetHeight;
use App\Enums\WidgetOrigin;
use App\Enums\WidgetWidth;
use App\Mcp\Resources\WidgetPreview;
use App\Mcp\Servers\WhisperMoneyServer;
use App\Mcp\Tools\CreateDashboard;
use App\Mcp\Tools\CreateWidget;
use App\Mcp\Tools\GetWidget;
use App\Mcp\Tools\GetWidgetSdk;
use App\Mcp\Tools\ListDashboards;
use App\Mcp\Tools\PlaceWidget;
use App\Mcp\Tools\RemoveWidget;
use App\Mcp\Tools\RenderWidget;
use App\Mcp\Tools\SetWidgetState;
use App\Mcp\Tools\UpdateWidget;
use App\Models\Account;
use App\Models\Category;
use App\Models\Dashboard;
use App\Models\DashboardWidget;
use App\Models\Label;
use App\Models\User;
use App\Models\WidgetDefinition;
use App\Services\Widgets\Gateway\ManifestValidator;
use App\Services\Widgets\WidgetCompiler;
use App\Services\Widgets\WidgetDefinitionService;
use App\Services\Widgets\WidgetRenderer;
use Illuminate\Process\PendingProcess;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Exceptions;
use Illuminate\Support\Facades\Process;
use Laravel\Mcp\Server\Attributes\Instructions;
use Laravel\Mcp\Server\Testing\TestResponse;

/**
 * Call a dashboard tool as $user with a read & write token.
 *
 * @param  class-string  $tool
 * @param  array<string, mixed>  $arguments
 */
function callDashboardTool(User $user, string $tool, array $arguments = []): TestResponse
{
    $user->withAccessToken($user->createToken('mcp', ['mcp:read', 'mcp:write'])->accessToken);

    return WhisperMoneyServer::actingAs($user)->tool($tool, $arguments);
}

/**
 * The JSON-RPC result of a tool call, `_meta` included.
 *
 * @return array<string, mixed>
 */
function dashboardToolResult(TestResponse $response): array
{
    return (fn (): array => $this->response->toArray()['result'])->call($response);
}

/**
 * The JSON the tool answered with.
 *
 * @return array<string, mixed>
 */
function dashboardToolJson(TestResponse $response): array
{
    return json_decode(dashboardToolResult($response)['content'][0]['text'], true, flags: JSON_THROW_ON_ERROR);
}

/**
 * @param  array<string, mixed>  $overrides
 * @return array<string, mixed>
 */
function mcpWidgetManifest(array $overrides = []): array
{
    return [
        'name' => 'Supermercado por mes',
        'size' => ['width' => '1/2', 'height' => 'm', 'allowed_widths' => ['1/2', '1/1']],
        'data' => [
            'accounts' => ['endpoint' => 'GET /accounts'],
        ],
        ...$overrides,
    ];
}

function mcpWidgetSource(): string
{
    return <<<'TSX'
        import { useWidgetData, Amount } from '@whisper-money/widget-sdk';

        export default function Widget() {
            const { accounts } = useWidgetData();

            return (
                <div className="flex h-full flex-col gap-2 p-4">
                    <p className="text-sm text-muted-foreground">Cuentas: {accounts.data.length}</p>
                    <Amount amount={1234} currency="EUR" />
                </div>
            );
        }
        TSX;
}

function savedMcpWidget(User $user, array $manifest = []): WidgetDefinition
{
    return app(WidgetDefinitionService::class)->create($user, mcpWidgetManifest($manifest), mcpWidgetSource(), WidgetOrigin::Mcp);
}

describe('dashboards', function () {
    it('lists the user\'s dashboards, what is on them and every widget they have', function () {
        $user = User::factory()->create();
        $dashboard = Dashboard::factory()->for($user)->create(['name' => 'Gastos']);
        $user->forceFill(['default_dashboard_id' => $dashboard->id])->save();
        $widget = WidgetDefinition::factory()->for($user)->create(['name' => 'Supermercado']);
        $placement = DashboardWidget::factory()->create(['dashboard_id' => $dashboard->id, 'widget_definition_id' => $widget->id, 'width' => '1/2', 'height' => 'm']);
        Dashboard::factory()->create(['name' => 'Someone else\'s']);

        $json = dashboardToolJson(callDashboardTool($user, ListDashboards::class)->assertOk());

        expect($json['default_dashboard_id'])->toBe($dashboard->id)
            ->and($json['dashboards'])->toHaveCount(1)
            ->and($json['dashboards'][0])->toMatchArray(['id' => $dashboard->id, 'name' => 'Gastos', 'is_default' => true])
            ->and($json['dashboards'][0]['widgets'][0])->toMatchArray(['placement_id' => $placement->id, 'widget_id' => $widget->id, 'width' => '1/2', 'height' => 'm'])
            ->and($json['widgets'][0])->toMatchArray(['id' => $widget->id, 'name' => 'Supermercado', 'last_error' => null]);
    });

    it('creates a dashboard after the user\'s others', function () {
        $user = User::factory()->create();
        Dashboard::factory()->for($user)->create(['position' => 3]);

        $json = dashboardToolJson(callDashboardTool($user, CreateDashboard::class, ['name' => 'Supermercado'])->assertOk());

        expect($user->dashboards()->whereKey($json['id'])->sole())
            ->name->toBe('Supermercado')
            ->position->toBe(4)
            ->and($json['url'])->toContain($json['id']);
    });

    it('refuses a dashboard past the cap or without a name', function () {
        $user = User::factory()->create();

        callDashboardTool($user, CreateDashboard::class, ['name' => ''])->assertHasErrors();

        Dashboard::factory()->for($user)->count(Dashboard::MAX_PER_USER)->create();

        callDashboardTool($user, CreateDashboard::class, ['name' => 'One more'])
            ->assertHasErrors(['You can have up to '.Dashboard::MAX_PER_USER.' dashboards.']);
    });
});

describe('widget reference', function () {
    it('documents the SDK, the closed lists, the classes, the endpoints and the rules', function () {
        $json = dashboardToolJson(callDashboardTool(User::factory()->create(), GetWidgetSdk::class)->assertOk());

        expect($json['rules'])->not->toBeEmpty()
            ->and(implode("\n", $json['rules']))->toContain('<Amount', 'privacyMode', 'dark:', 'container', 'language', "get(obj, 'target')", 'network', 'new RegExp(pattern, flags)')
            ->and($json['modules']['@whisper-money/widget-sdk']['values'])->toContain('useWidgetData', 'useWidgetEnv', 'get', 'wm')
            ->and($json['modules']['@whisper-money/widget-sdk']['components'])->toHaveKey('Amount')
            ->and($json['modules']['recharts']['components']['Bar'])->toHaveKey('dataKey')
            ->and($json['modules']['react']['exports'])->toContain('useState')->not->toContain('useRef')
            ->and($json['globals'])->toContain('Math')->not->toContain('fetch', 'RegExp')
            ->and($json['constructor_only'])->toBe(['RegExp'])
            ->and($json['tags']['html'])->toContain('div')->not->toContain('img')
            ->and($json['forbidden_property_names'])->toContain('constructor', 'target')
            ->and($json['classes']['base'])->toContain('flex')
            ->and($json['classes']['container_variants']['variants'])->toContain('@sm:', '@3xl:')
            ->and($json['manifest']['widths'])->toBe(['1/3', '1/2', '1/1'])
            ->and($json['manifest']['heights'])->toBe(['m', 'l', 'a'])
            ->and($json['manifest']['variables'])->toBe(['{{range.from}}', '{{range.to}}'])
            ->and($json['manifest']['frames'])->toBe(['card', 'none'])
            ->and($json['manifest']['shape'])->toContain('frame?')
            ->and($json['manifest']['example_frameless']['frame'])->toBe('none')
            ->and($json['manifest']['example_frameless']['size']['height'])->toBe('a')
            ->and(implode("\n", $json['rules']))->toContain('frame: "none"', 'never nest cards', 'on a phone it grows with the widget', 'a (auto) is for content with a height of its own', 'never a')
            ->and(collect($json['endpoints'])->firstWhere('endpoint', 'GET /analytics/aggregate')['params'])->toHaveKeys(['group_by', 'from', 'to', 'category_ids'])
            ->and(collect($json['endpoints'])->firstWhere('endpoint', 'GET /transactions')['listable'])->toBeTrue();
    });

    it('documents widget state as the save and the SDK take it', function () {
        $json = dashboardToolJson(callDashboardTool(User::factory()->create(), GetWidgetSdk::class)->assertOk());
        $example = $json['manifest']['example_with_state'];

        expect($json['modules']['@whisper-money/widget-sdk']['values'])->toContain('useWidgetState')
            ->and($json['manifest']['shape'])->toContain('state?')
            ->and($json['manifest']['state_types'])->toBe(['string', 'number', 'boolean', 'array', 'record'])
            ->and($json['limits']['state_bytes_per_widget'])->toBe(16_384)
            ->and(implode("\n", $json['rules']))->toContain('useWidgetState', 'only from a user action on the widget', 'never write')
            ->and(app(ManifestValidator::class)->validate($example)['state'])->toBe($example['state']);

        $source = <<<'TSX'
            import { Button, useWidgetState } from '@whisper-money/widget-sdk';

            export default function Rent() {
                const [skipped, setSkipped] = useWidgetState('skippedMonths');
                const month = '2026-08';

                return (
                    <Button variant="ghost" size="sm" onClick={() => setSkipped((months) => (months.includes(month) ? months.filter((m) => m !== month) : [...months, month]))}>
                        {skipped.includes(month) ? 'Esperado' : 'No esperado'}
                    </Button>
                );
            }
            TSX;

        expect(app(WidgetCompiler::class)->compile($source)->errors)->toBe([]);
    });

    it('documents wm.open: its destinations, and that it only works from a click', function () {
        $json = dashboardToolJson(callDashboardTool(User::factory()->create(), GetWidgetSdk::class)->assertOk());
        $rules = implode("\n", $json['rules']);

        expect($rules)->toContain(
            'wm.download(filename, content)',
            'wm.open(destination)',
            'only work from a user action on the widget',
            '{ account: accountId }',
            '{ budget: budgetId }',
            '{ transactions: { categoryIds, categoryTypes, accountIds, labelIds, dateFrom, dateTo, cashflowBlock, amountMin, amountMax, currency, creditorName, debtorName, categorySource, search } }',
            'YYYY-MM-DD',
            'needs both dateFrom and dateTo',
            'minor units',
            'need currency',
            'Never a URL',
        );
    });

    it('documents the dialogs wm.open opens: new transaction and import, on an optional account, saving nothing unconfirmed', function () {
        $rules = implode("\n", dashboardToolJson(callDashboardTool(User::factory()->create(), GetWidgetSdk::class)->assertOk())['rules']);

        expect($rules)->toContain(
            '{ newTransaction: { accountId? } }',
            '{ import: { accountId? } }',
            'nothing is saved or imported until the user confirms',
            'the dashboard reloads',
            'opens on its usual default',
        );
    });

    it('puts the phone first: every widget is drawn on the desktop grid and on a phone', function () {
        $json = dashboardToolJson(callDashboardTool(User::factory()->create(), GetWidgetSdk::class)->assertOk());
        $instructions = (new ReflectionClass(WhisperMoneyServer::class))->getAttributes(Instructions::class)[0]->getArguments()[0];

        expect($json['rules'][0])->toContain('drawn twice', '1/3, 1/2 or 1/1', 'on a phone', WidgetRenderer::PHONE_CELL_WIDTH.'px', 'isCompact is true', 'container variants', 'never viewport ones', 'responsive_example', 'render_widget draws both')
            // Said once, up front: no other rule repeats it.
            ->and(collect($json['rules'])->slice(1)->filter(fn (string $rule): bool => str_contains($rule, 'viewport')))->toBeEmpty()
            ->and($instructions)->toContain('Every widget is', 'on a phone (one', WidgetRenderer::PHONE_CELL_WIDTH.'px wide', 'review both the desktop and the phone render')
            ->not->toContain('phones are not drawn');
    });

    it('shows a responsive widget that compiles: stacked on a phone, side by side from @xl', function () {
        $example = dashboardToolJson(callDashboardTool(User::factory()->create(), GetWidgetSdk::class)->assertOk())['responsive_example'];

        expect($example['source'])->toContain('@xl:flex-row', 'flex-col', 'isCompact')
            ->and($example['manifest']['data']['spending']['endpoint'])->toBe('GET /analytics/spending-by-category');

        $compilation = app(WidgetCompiler::class)->compile($example['source']);

        expect($compilation->ok)->toBeTrue(json_encode($compilation->errors) ?: '');
    });

    it('documents <TransactionList>: every prop it takes, and an example that compiles', function () {
        $json = dashboardToolJson(callDashboardTool(User::factory()->create(), GetWidgetSdk::class)->assertOk());
        $docs = $json['component_docs']['TransactionList'];
        $props = array_values(array_diff(array_keys($json['modules']['@whisper-money/widget-sdk']['components']['TransactionList']), ['key']));

        expect(implode("\n", $json['rules']))->toContain('<TransactionList', 'not a hand-made Table')
            ->and(array_keys($docs['props']))->toEqualCanonicalizing($props)
            ->and($docs['example']['manifest']['data']['tx']['endpoint'])->toBe('GET /transactions');

        $compilation = app(WidgetCompiler::class)->compile($docs['example']['source']);

        expect($compilation->ok)->toBeTrue(json_encode($compilation->errors) ?: '');
    });

    it('documents <Dialog> and the interactive primitives: every Dialog prop, and an example that compiles', function () {
        $json = dashboardToolJson(callDashboardTool(User::factory()->create(), GetWidgetSdk::class)->assertOk());
        $docs = $json['component_docs']['Dialog'];
        $components = $json['modules']['@whisper-money/widget-sdk']['components'];
        $props = array_values(array_diff(array_keys($components['Dialog']), ['key']));

        expect(implode("\n", $json['rules']))->toContain('<Dialog>', 'never an event', 'component_docs.Dialog')
            ->and(array_keys($docs['props']))->toEqualCanonicalizing($props)
            ->and($components['Input']['onCommit'])->toBe('callback')
            ->and($components['DropdownMenuItem']['onSelect'])->toBe('handler')
            ->and($docs['example']['source'])->toContain('<Dialog', '<Tabs', '<TabsContent', 'BarChart', '<DropdownMenuItem', '<Input');

        foreach (['DropdownMenu', 'DropdownMenuTrigger', 'DropdownMenuContent', 'DropdownMenuItem', 'Popover', 'PopoverTrigger', 'PopoverContent', 'Tabs', 'TabsContent', 'Input', 'Switch', 'Select', 'SelectItem', 'Label'] as $component) {
            expect($docs['summary'])->toContain("<{$component}");
        }

        $compilation = app(WidgetCompiler::class)->compile($docs['example']['source']);

        expect($compilation->ok)->toBeTrue(json_encode($compilation->errors) ?: '');
    });
});

describe('widgets', function () {
    it('creates a widget from a manifest and TSX and hands its preview to the MCP App', function () {
        $user = User::factory()->create(['currency_code' => 'EUR']);
        Account::factory()->create(['user_id' => $user->id]);
        $category = Category::factory()->create(['user_id' => $user->id, 'name' => 'Moto', 'icon' => 'Car', 'color' => 'red']);
        $label = Label::factory()->create(['user_id' => $user->id, 'name' => 'Panigale', 'color' => 'blue']);

        $response = callDashboardTool($user, CreateWidget::class, ['manifest' => mcpWidgetManifest(), 'source' => mcpWidgetSource()])->assertOk();
        $json = dashboardToolJson($response);
        $preview = dashboardToolResult($response)['_meta']['whisper-money/widget-preview'];
        $widget = $user->widgetDefinitions()->sole();

        expect($json['saved'])->toBeTrue()
            ->and($json['next'])->toContain('render_widget', 'review both the desktop and the phone render', 'place_widget')
            ->and($json['widget'])->toMatchArray(['id' => $widget->id, 'name' => 'Supermercado por mes', 'revision' => 1, 'created_via' => 'mcp', 'source' => mcpWidgetSource()])
            ->and($json['widget'])->not->toHaveKey('compiled_js')
            ->and($json['data_failures'])->toBe([])
            ->and($preview)->toMatchArray(['widget_id' => $widget->id, 'revision' => 1, 'js' => $widget->compiled_js, 'size' => ['width' => '1/2', 'height' => 'm'], 'frame' => 'card', 'failures' => [], 'data_too_large' => false, 'currency' => 'EUR', 'chart_color_scheme' => 'colorful'])
            ->and($preview['data']['accounts']['data'])->toHaveCount(1)
            ->and($preview['categories'])->toContain(['id' => $category->id, 'name' => 'Moto', 'icon' => 'Car', 'color' => 'red', 'type' => $category->type->value, 'cashflow_direction' => $category->cashflow_direction->value, 'parent_id' => null])
            ->and($preview['labels'])->toBe([['id' => $label->id, 'name' => 'Panigale', 'color' => 'blue']]);
    });

    it('hands the frame the manifest asks for to the preview', function () {
        $user = User::factory()->create();

        $response = callDashboardTool($user, CreateWidget::class, ['manifest' => mcpWidgetManifest(['frame' => 'none']), 'source' => mcpWidgetSource()])->assertOk();

        expect(dashboardToolResult($response)['_meta']['whisper-money/widget-preview']['frame'])->toBe('none')
            ->and($user->widgetDefinitions()->sole()->manifest['frame'])->toBe('none');
    });

    it('hands back every reason a widget was not saved, where and why', function () {
        $user = User::factory()->create();

        $response = callDashboardTool($user, CreateWidget::class, [
            'manifest' => mcpWidgetManifest(['data' => ['accounts' => ['endpoint' => 'DELETE /accounts']]]),
            'source' => "export default function W() { return <div>{fetch('https://evil.test')}</div>; }",
        ])->assertHasErrors();
        $errors = json_decode(dashboardToolResult($response)['content'][0]['text'], true)['errors'];

        expect(collect($errors)->pluck('path'))->toContain('manifest.data.accounts.endpoint')
            ->and(collect($errors)->firstWhere('path', 'manifest.data.accounts.endpoint')['message'])->toContain('only GET endpoints')
            ->and(collect($errors)->first(fn (array $error): bool => str_starts_with($error['path'], 'source:'))['message'])->toContain('fetch')
            ->and($user->widgetDefinitions()->exists())->toBeFalse();
    });

    it('tells the agent which data calls the API refuses, which the dashboard would show instead of the widget', function () {
        $user = User::factory()->create();
        $manifest = mcpWidgetManifest(['data' => ['accounts' => ['endpoint' => 'GET /analytics/aggregate', 'params' => ['group_by' => ['nonsense']]]]]);

        $response = callDashboardTool($user, CreateWidget::class, ['manifest' => $manifest, 'source' => mcpWidgetSource()])->assertOk();
        $failures = dashboardToolJson($response)['data_failures'];

        expect($failures)->toHaveCount(1)
            ->and($failures[0])->toMatchArray(['key' => 'accounts', 'status' => 422])
            ->and($failures[0]['message'])->not->toBeEmpty()
            ->and(dashboardToolResult($response)['_meta']['whisper-money/widget-preview']['failures'])->toBe($failures);
    });

    it('saves a fix as a new revision, keeping what was not passed, and clears the old error', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        app(WidgetDefinitionService::class)->recordError($widget, 1, ['phase' => 'render', 'message' => 'accounts is undefined', 'stack' => null, 'component_stack' => null]);
        $fixed = str_replace('Cuentas', 'Mis cuentas', mcpWidgetSource());

        $json = dashboardToolJson(callDashboardTool($user, UpdateWidget::class, ['widget_id' => $widget->id, 'source' => $fixed])->assertOk());

        expect($json['widget'])->toMatchArray(['revision' => 2, 'source' => $fixed, 'last_error' => null])
            ->and($json['next'])->toContain('render_widget', 'review both the desktop and the phone render', 'Only then place it')
            ->and($json['widget']['manifest'])->toEqual($widget->manifest)
            ->and(collect($json['widget']['revisions'])->pluck('number')->all())->toBe([2, 1]);
    });

    it('needs something to change', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);

        callDashboardTool($user, UpdateWidget::class, ['widget_id' => $widget->id])
            ->assertHasErrors(['Pass the new manifest, the new source or both.']);
    });

    it('returns the last runtime error the dashboard caught, with its revision', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        app(WidgetDefinitionService::class)->recordError($widget, 1, [
            'phase' => 'render',
            'message' => "Cannot read properties of undefined (reading 'length')",
            'stack' => "TypeError: Cannot read properties of undefined (reading 'length')\n    at k (data:text/javascript;charset=utf-8,import%7BuseMemo%20as%20g%7Dfrom%22data%3Atext%22;function%20k()%7B%7Dexport%7Bk%20as%20default%7D%3B:1:1816)",
            'component_stack' => null,
        ]);

        $json = dashboardToolJson(callDashboardTool($user, GetWidget::class, ['widget_id' => $widget->id])->assertOk());

        expect($json['widget']['last_error'])->toMatchArray([
            'revision' => 1,
            'phase' => 'render',
            'message' => "Cannot read properties of undefined (reading 'length')",
            'stack' => "TypeError: Cannot read properties of undefined (reading 'length')\n    at k (widget.js:1:1816)",
        ])->and($json['widget']['last_error']['at'])->not->toBeNull();
    });

    it('places a widget at its default size or one its manifest allows, never another', function () {
        $user = User::factory()->create();
        $dashboard = Dashboard::factory()->for($user)->create();
        $widget = savedMcpWidget($user);

        $default = dashboardToolJson(callDashboardTool($user, PlaceWidget::class, ['dashboard_id' => $dashboard->id, 'widget_id' => $widget->id])->assertOk());
        $wide = dashboardToolJson(callDashboardTool($user, PlaceWidget::class, ['dashboard_id' => $dashboard->id, 'widget_id' => $widget->id, 'width' => '1/1', 'height' => 'm'])->assertOk());

        callDashboardTool($user, PlaceWidget::class, ['dashboard_id' => $dashboard->id, 'widget_id' => $widget->id, 'width' => '1/3', 'height' => 'm'])
            ->assertHasErrors()
            ->assertSee('does not admit the size 1/3');

        expect($default)->toMatchArray(['placed' => true, 'width' => '1/2', 'height' => 'm'])
            ->and($wide)->toMatchArray(['width' => '1/1', 'height' => 'm'])
            ->and($dashboard->widgets()->get())
            ->toHaveCount(2)
            ->each(fn ($placement) => $placement->height->toBe(WidgetHeight::Medium))
            ->and($dashboard->widgets()->pluck('width')->map->value->all())->toBe([WidgetWidth::Half->value, WidgetWidth::Full->value]);
    });

    it('places a widget at the auto height only when its manifest allows it', function () {
        $user = User::factory()->create();
        $dashboard = Dashboard::factory()->for($user)->create();
        $fixed = savedMcpWidget($user);
        $auto = savedMcpWidget($user, ['name' => 'KPIs', 'size' => ['width' => '1/1', 'height' => 'm', 'allowed_heights' => ['m', 'a']]]);

        callDashboardTool($user, PlaceWidget::class, ['dashboard_id' => $dashboard->id, 'widget_id' => $fixed->id, 'width' => '1/2', 'height' => 'a'])
            ->assertHasErrors()
            ->assertSee('does not admit the size 1/2 × a');

        $placed = dashboardToolJson(callDashboardTool($user, PlaceWidget::class, ['dashboard_id' => $dashboard->id, 'widget_id' => $auto->id, 'width' => '1/1', 'height' => 'a'])->assertOk());

        expect($placed)->toMatchArray(['placed' => true, 'width' => '1/1', 'height' => 'a'])
            ->and($dashboard->widgets()->sole()->height)->toBe(WidgetHeight::Auto);
    });

    it('takes a widget off a dashboard and keeps the widget', function () {
        $user = User::factory()->create();
        $dashboard = Dashboard::factory()->for($user)->create();
        $widget = savedMcpWidget($user);
        $placement = app(WidgetDefinitionService::class)->place($dashboard, $widget);

        callDashboardTool($user, RemoveWidget::class, ['dashboard_id' => $dashboard->id, 'placement_id' => $placement->id])
            ->assertOk()
            ->assertSee('"removed":true');

        expect($dashboard->widgets()->exists())->toBeFalse()
            ->and($widget->fresh())->not->toBeNull();
    });
});

describe('permissions', function () {
    it('treats another user\'s dashboards and widgets as ones that do not exist', function (string $tool, Closure $arguments, string $message) {
        $user = User::factory()->create();
        $other = User::factory()->create();
        $theirDashboard = Dashboard::factory()->for($other)->create();
        $theirWidget = savedMcpWidget($other);
        $ownDashboard = Dashboard::factory()->for($user)->create();
        $ownWidget = savedMcpWidget($user);
        $theirPlacement = app(WidgetDefinitionService::class)->place($theirDashboard, $theirWidget);

        callDashboardTool($user, $tool, $arguments($theirDashboard, $theirWidget, $ownDashboard, $ownWidget, $theirPlacement))
            ->assertHasErrors()
            ->assertSee($message);

        expect($theirWidget->fresh()->revision)->toBe(1)
            ->and($theirDashboard->widgets()->count())->toBe(1);
    })->with([
        'get_widget' => [GetWidget::class, fn ($dashboard, $widget) => ['widget_id' => $widget->id], 'No widget with id'],
        'render_widget' => [RenderWidget::class, fn ($dashboard, $widget) => ['widget_id' => $widget->id], 'No widget with id'],
        'update_widget' => [UpdateWidget::class, fn ($dashboard, $widget) => ['widget_id' => $widget->id, 'source' => mcpWidgetSource()], 'No widget with id'],
        'set_widget_state' => [SetWidgetState::class, fn ($dashboard, $widget) => ['widget_id' => $widget->id, 'values' => ['note' => 'x']], 'No widget with id'],
        'place their widget' => [PlaceWidget::class, fn ($dashboard, $widget, $ownDashboard) => ['dashboard_id' => $ownDashboard->id, 'widget_id' => $widget->id], 'No widget with id'],
        'place on their dashboard' => [PlaceWidget::class, fn ($dashboard, $widget, $ownDashboard, $ownWidget) => ['dashboard_id' => $dashboard->id, 'widget_id' => $ownWidget->id], 'No dashboard with id'],
        'remove from their dashboard' => [RemoveWidget::class, fn ($dashboard, $widget, $ownDashboard, $ownWidget, $placement) => ['dashboard_id' => $dashboard->id, 'placement_id' => $placement->id], 'No dashboard with id'],
        'remove their placement through own dashboard' => [RemoveWidget::class, fn ($dashboard, $widget, $ownDashboard, $ownWidget, $placement) => ['dashboard_id' => $ownDashboard->id, 'placement_id' => $placement->id], 'No widget placed with id'],
    ]);

    it('refuses a read-only token on the write tools', function () {
        $user = User::factory()->create();
        $user->withAccessToken($user->createToken('mcp', ['mcp:read'])->accessToken);

        WhisperMoneyServer::actingAs($user)->tool(CreateDashboard::class, ['name' => 'Nope'])
            ->assertHasErrors(['This token is read-only. Create a read & write token to make changes.']);
    });
});

describe('gate', function () {
    $tools = [
        'list_dashboards' => [ListDashboards::class],
        'create_dashboard' => [CreateDashboard::class],
        'get_widget_sdk' => [GetWidgetSdk::class],
        'create_widget' => [CreateWidget::class],
        'update_widget' => [UpdateWidget::class],
        'get_widget' => [GetWidget::class],
        'render_widget' => [RenderWidget::class],
        'place_widget' => [PlaceWidget::class],
        'remove_widget' => [RemoveWidget::class],
        'set_widget_state' => [SetWidgetState::class],
    ];

    it('tells the agent the user needs the Standard plan, with the upgrade link', function (string $tool) {
        config(['subscriptions.enabled' => true]);

        callDashboardTool(User::factory()->create(), $tool)
            ->assertHasErrors()
            ->assertSee(['Custom dashboards and widgets are part of the paid Standard plan', route('subscribe')]);
    })->with($tools);

    it('works on the Standard plan with subscriptions on', function () {
        config(['subscriptions.enabled' => true]);

        callDashboardTool(User::factory()->subscribed()->create(), ListDashboards::class)->assertOk();
    });

    it('is closed to the shared demo and press accounts', function (string $tool, string $account) {
        config(["app.{$account}.email" => "{$account}@example.test"]);

        callDashboardTool(User::factory()->create(['email' => "{$account}@example.test"]), $tool)
            ->assertHasErrors()
            ->assertSee('not available on the shared demo and press accounts');
    })->with($tools)->with(['demo', 'press']);
});

describe('widget state', function () {
    $stateManifest = fn (array $state = ['skippedMonths' => ['type' => 'array', 'of' => 'string'], 'expectedRent' => ['type' => 'number', 'default' => 900]]): array => ['state' => $state];

    it('returns every declared key with its value and when it was written', function () use ($stateManifest) {
        $this->freezeTime();
        $user = User::factory()->create();
        $widget = savedMcpWidget($user, $stateManifest());
        app(WidgetDefinitionService::class)->setState($widget, ['skippedMonths' => ['2026-08']]);

        $response = callDashboardTool($user, GetWidget::class, ['widget_id' => $widget->id])->assertOk();

        // MySQL keeps JSON keys in an order of its own.
        expect(dashboardToolJson($response)['widget']['state'])->toEqual([
            'skippedMonths' => ['value' => ['2026-08'], 'updated_at' => now()->toIso8601String()],
            'expectedRent' => ['value' => 900, 'updated_at' => null],
        ])->and(dashboardToolResult($response)['_meta']['whisper-money/widget-preview']['state'])
            ->toEqual((object) ['skippedMonths' => ['2026-08'], 'expectedRent' => 900]);
    });

    it('writes the keys it is given, leaves the rest and saves no revision', function () use ($stateManifest) {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user, $stateManifest());
        app(WidgetDefinitionService::class)->setState($widget, ['skippedMonths' => ['2026-08']]);

        $json = dashboardToolJson(callDashboardTool($user, SetWidgetState::class, ['widget_id' => $widget->id, 'values' => ['expectedRent' => 950.5]])->assertOk());

        expect($json['saved'])->toBeTrue()
            ->and($json['state']['expectedRent']['value'])->toBe(950.5)
            ->and($json['state']['skippedMonths']['value'])->toBe(['2026-08'])
            ->and($widget->fresh()->revision)->toBe(1);
    });

    it('refuses keys the manifest does not declare and values of another type, writing none', function () use ($stateManifest) {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user, $stateManifest());

        callDashboardTool($user, SetWidgetState::class, ['widget_id' => $widget->id, 'values' => ['expectedRent' => 1000, 'skippedMonths' => 'august', 'rent' => 1]])
            ->assertHasErrors()
            ->assertSee(['state.skippedMonths', 'It must be a list of strings.', 'state.rent', 'It declares: ']);

        expect($widget->fresh()->state)->toBeNull();
    });

    it('needs values to write', function () use ($stateManifest) {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user, $stateManifest());

        callDashboardTool($user, SetWidgetState::class, ['widget_id' => $widget->id])
            ->assertHasErrors(['Pass values: the state keys to write, each with its new value.']);
    });

    it('tells the agent which stored keys a new manifest dropped', function () use ($stateManifest) {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user, $stateManifest());
        app(WidgetDefinitionService::class)->setState($widget, ['skippedMonths' => ['2026-08'], 'expectedRent' => 950]);

        $json = dashboardToolJson(callDashboardTool($user, UpdateWidget::class, [
            'widget_id' => $widget->id,
            'manifest' => mcpWidgetManifest($stateManifest(['skippedMonths' => ['type' => 'array', 'of' => 'string']])),
        ])->assertOk());

        expect($json['state_dropped_keys'])->toBe(['expectedRent'])
            ->and($json['widget']['state'])->toHaveKeys(['skippedMonths'])
            ->and($json['widget']['state']['skippedMonths']['value'])->toBe(['2026-08']);
    });

    it('says nothing about state when the update drops none', function () use ($stateManifest) {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user, $stateManifest());
        app(WidgetDefinitionService::class)->setState($widget, ['skippedMonths' => ['2026-08']]);

        $json = dashboardToolJson(callDashboardTool($user, UpdateWidget::class, ['widget_id' => $widget->id, 'source' => mcpWidgetSource()])->assertOk());

        expect($json)->not->toHaveKey('state_dropped_keys')
            ->and($json['widget']['state']['skippedMonths']['value'])->toBe(['2026-08']);
    });

    it('answers an empty state as an object', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);

        $text = dashboardToolResult(callDashboardTool($user, GetWidget::class, ['widget_id' => $widget->id])->assertOk())['content'][0]['text'];

        expect($text)->toContain('"state":{}');
    });
});

describe('render_widget', function () {
    /*
     * The browser is faked here: these are the tool's rules (whose widget,
     * what it hands the browser, how it answers each outcome).
     * tests/Browser/RenderWidgetTest.php draws widgets in real Chromium.
     */
    beforeEach(function () {
        $this->mock(WidgetPreview::class)->shouldReceive('document')->andReturn('<!DOCTYPE html><div id="widget-preview"></div>');
        $this->jobs = [];
    });

    /**
     * Answer every render with what each device drew ($output, or
     * $byDevice[device] over it), keeping the job each one was given.
     *
     * @param  array<string, mixed>  $output
     * @param  array<string, array<string, mixed>>  $byDevice
     */
    function fakeRenderBrowser(object $test, array $output, int $exitCode = 0, string $errorOutput = '', array $byDevice = [], array $dialogs = []): void
    {
        Process::fake(function (PendingProcess $process) use ($test, $output, $exitCode, $errorOutput, $byDevice, $dialogs) {
            $job = json_decode((string) file_get_contents((string) last($process->command)), true);
            $test->jobs[] = $job;
            $renders = array_map(fn (array $render): array => [
                'device' => $render['device'],
                ...$output,
                ...($byDevice[$render['device']] ?? []),
                // A device asked for its dialogs answers with what $dialogs says it drew.
                ...(isset($render['dialogs']) ? ['dialogs' => $dialogs[$render['device']] ?? drawnDialogsOutput()] : []),
            ], $job['renders']);

            return Process::result((string) json_encode(['renders' => $renders]), $errorOutput, $exitCode);
        });
    }

    /** @return array<string, mixed> */
    function drawnWidgetOutput(array $overrides = []): array
    {
        return [
            'timed_out' => false,
            'status' => 'ready',
            'html' => '<div class="wm-widget"><p>Cuentas: 1</p></div>',
            'truncated' => false,
            'diagnostics' => [],
            'errors' => [],
            'console' => [],
            'content_height' => 120,
            'cell_height' => 256,
            'cell_width' => 604,
            ...$overrides,
        ];
    }

    /**
     * What the page drawn with every Dialog open answers.
     *
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    function drawnDialogsOutput(array $overrides = []): array
    {
        return [
            'timed_out' => false,
            'console' => [],
            'status' => 'ready',
            'errors' => [],
            'dialogs' => [[
                'title' => 'Alquiler',
                'size' => 'lg',
                'drawn_as' => 'dialog',
                'width_px' => 768,
                'height_px' => 420,
                'content_height_px' => 300,
                'scrolls' => false,
                'diagnostics' => [],
                'truncated' => false,
                'html' => '<div class="wm-widget"><p>Últimos meses</p></div>',
            ]],
            ...$overrides,
        ];
    }

    it('draws the user\'s widget on the desktop dashboard and on a phone by default, and answers with each', function () {
        $user = User::factory()->create();
        Account::factory()->for($user)->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput(), byDevice: ['phone' => ['content_height' => 300, 'cell_width' => 342]]);

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id])->assertOk());

        expect($json)->toMatchArray([
            'rendered' => true,
            'widget_id' => $widget->id,
            'revision' => 1,
            'data_failures' => [],
        ])->and(array_keys($json['renders']))->toBe(['desktop', 'phone'])
            ->and($json['renders']['desktop'])->toMatchArray([
                'rendered' => true,
                'status' => 'ready',
                'size' => ['width' => '1/2', 'height' => 'm', 'width_px' => 604, 'height_px' => 256, 'content_height_px' => 120],
                'diagnostics' => [],
                'errors' => [],
                'html_truncated' => false,
                'html' => '<div class="wm-widget"><p>Cuentas: 1</p></div>',
            ])
            // A phone's cell spans the row and grows past its height.
            ->and($json['renders']['phone']['size'])->toBe(['width' => '1/2', 'height' => 'm', 'width_px' => 342, 'height_px' => null, 'min_height_px' => 256, 'content_height_px' => 300])
            ->and($json['next'])->toContain('No layout problems found on desktop or phone');

        // One browser, both devices: the preview's own page and payload, with the data.
        expect($this->jobs)->toHaveCount(1);
        [$job] = $this->jobs;
        expect($job['theme'])->toBe('light')
            ->and($job['renders'])->toBe([
                ['device' => 'desktop', 'cell' => ['width' => 604, 'height' => 256], 'viewport' => ['width' => 604, 'height' => 256]],
                ['device' => 'phone', 'cell' => ['width' => 342, 'height' => null, 'min_height' => 256], 'viewport' => ['width' => 390, 'height' => 844]],
            ])
            // The markup budget is shared between the two.
            ->and($job['max_html_length'])->toBe(15_000)
            ->and($job['payload']['widget_id'])->toBe($widget->id)
            ->and($job['payload']['data']['accounts']['data'])->toHaveCount(1)
            ->and($job['html'])->toEndWith('.html');
    });

    it('draws only the device asked for, with the whole markup budget', function (string $device) {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput());

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id, 'device' => $device])->assertOk());

        expect(array_keys($json['renders']))->toBe([$device])
            ->and(array_column($this->jobs[0]['renders'], 'device'))->toBe([$device])
            ->and($this->jobs[0]['max_html_length'])->toBe(30_000)
            // Not done until both were looked at.
            ->and($json['next'])->toContain('device "both"');
    })->with(['desktop', 'phone']);

    it('draws it in another size and theme when asked, and tells the widget so', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput());

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, [
            'widget_id' => $widget->id, 'theme' => 'dark', 'width' => '1/1', 'height' => 'a',
        ])->assertOk());

        expect($json['renders']['desktop']['size'])->toMatchArray(['width' => '1/1', 'height' => 'a', 'width_px' => 1232, 'height_px' => null])
            ->and($json['renders']['phone']['size'])->toMatchArray(['width' => '1/1', 'height' => 'a', 'width_px' => 342, 'height_px' => null, 'min_height_px' => null])
            ->and($this->jobs[0]['theme'])->toBe('dark')
            ->and($this->jobs[0]['renders'][0]['cell'])->toBe(['width' => 1232, 'height' => null])
            ->and($this->jobs[0]['renders'][0]['viewport'])->toBe(['width' => 1232, 'height' => 2000])
            ->and($this->jobs[0]['payload']['size'])->toBe(['width' => '1/1', 'height' => 'a']);
    });

    it('draws every dialog open at each device\'s real size when asked, apart from the cell', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput(), dialogs: ['phone' => drawnDialogsOutput([
            'dialogs' => [[...drawnDialogsOutput()['dialogs'][0], 'width_px' => 390, 'height_px' => 500]],
            'console' => [['type' => 'warning', 'text' => 'dialog only']],
        ])]);

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id, 'open_dialogs' => true])->assertOk());

        [$job] = $this->jobs;
        // The cell is drawn as always; the dialogs on a desktop screen and on the phone.
        expect($job['renders'][0])->toBe([
            'device' => 'desktop',
            'cell' => ['width' => 604, 'height' => 256],
            'viewport' => ['width' => 604, 'height' => 256],
            'dialogs' => ['viewport' => ['width' => 1280, 'height' => 800]],
        ])
            ->and($job['renders'][1]['viewport'])->toBe(['width' => 390, 'height' => 844])
            ->and($job['renders'][1]['dialogs'])->toBe(['viewport' => ['width' => 390, 'height' => 844]])
            // The cell keeps its budget; the dialogs of a device get as much again.
            ->and($job['max_html_length'])->toBe(15_000);

        expect($json['rendered'])->toBeTrue()
            ->and($json['renders']['desktop']['html'])->toBe('<div class="wm-widget"><p>Cuentas: 1</p></div>')
            ->and($json['renders']['desktop']['dialogs'])->toBe([
                'status' => 'ready',
                'drawn' => [[
                    'title' => 'Alquiler',
                    'size' => 'lg',
                    'drawn_as' => 'dialog',
                    'width_px' => 768,
                    'height_px' => 420,
                    'content_height_px' => 300,
                    'scrolls' => false,
                    'diagnostics' => [],
                    'html_truncated' => false,
                    'html' => '<div class="wm-widget"><p>Últimos meses</p></div>',
                ]],
                'errors' => [],
                'console' => [],
            ])
            ->and($json['renders']['phone']['dialogs']['drawn'][0]['width_px'])->toBe(390)
            ->and($json['renders']['phone']['dialogs']['console'][0]['text'])->toBe('dialog only')
            ->and($json['renders']['phone']['console'])->toBe([])
            ->and($json['next'])->toContain('Read each dialog\'s html too');
    });

    it('leaves the dialogs out unless asked for', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput());

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id, 'open_dialogs' => false])->assertOk());

        expect($this->jobs[0]['renders'][0])->not->toHaveKey('dialogs')
            ->and($this->jobs[0]['max_html_length'])->toBe(15_000)
            ->and($json['renders']['desktop'])->not->toHaveKey('dialogs')
            ->and($json['next'])->not->toContain('dialog');
    });

    it('says what went wrong with the dialogs open', function (array $dialogs, string $next) {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput(), dialogs: ['desktop' => $dialogs, 'phone' => $dialogs]);

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id, 'open_dialogs' => true])->assertOk());

        // The cell drew fine: only the dialogs failed.
        expect($json['rendered'])->toBeTrue()
            ->and($json['next'])->toContain($next);
    })->with([
        'a crash inside one' => [drawnDialogsOutput([
            'status' => 'crashed',
            'errors' => [['phase' => 'render', 'message' => 'boom', 'stack' => "Error: boom\n    at D (data:text/javascript;base64,aW1wb3J0:9:1)", 'componentStack' => null]],
        ]), 'With its dialogs open the widget failed on desktop and phone'],
        'a timeout' => [['timed_out' => true, 'console' => []], 'With its dialogs open the widget failed on desktop and phone'],
        'no dialog at all' => [drawnDialogsOutput(['dialogs' => []]), 'No Dialog was drawn on desktop and phone'],
        'a layout problem' => [drawnDialogsOutput(['dialogs' => [[...drawnDialogsOutput()['dialogs'][0], 'diagnostics' => [['kind' => 'chart_empty', 'message' => 'No series.']]]]]), 'Fix the diagnostics of the dialogs on desktop and phone'],
        'a dialog cut short' => [drawnDialogsOutput(['dialogs' => [[...drawnDialogsOutput()['dialogs'][0], 'truncated' => true]]]), 'The html of desktop and phone was cut short'],
    ]);

    it('makes the stack of an error in a dialog readable', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput(), dialogs: ['desktop' => drawnDialogsOutput([
            'status' => 'crashed',
            'errors' => [['phase' => 'render', 'message' => 'boom', 'stack' => "Error: boom\n    at D (data:text/javascript;base64,aW1wb3J0:9:1)", 'componentStack' => null]],
        ])]);

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id, 'device' => 'desktop', 'open_dialogs' => true])->assertOk());

        expect($json['renders']['desktop']['dialogs']['status'])->toBe('crashed')
            ->and($json['renders']['desktop']['dialogs']['errors'][0]['stack'])->toContain('at D (widget.js:9:1)');
    });

    it('reports a browser that answers dialogs it was not asked for, or none it was', function (array $arguments, bool $answersDialogs) {
        Exceptions::fake();
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        Process::fake(fn (PendingProcess $process) => Process::result((string) json_encode(['renders' => array_map(fn (array $render): array => [
            'device' => $render['device'],
            ...drawnWidgetOutput(),
            ...($answersDialogs ? ['dialogs' => drawnDialogsOutput()] : []),
        ], json_decode((string) file_get_contents((string) last($process->command)), true)['renders'])])));

        callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id, ...$arguments])
            ->assertHasErrors(['an error on our side']);

        Exceptions::assertReported(fn (RuntimeException $exception): bool => str_contains($exception->getMessage(), 'unexpected output shape'));
    })->with([
        'unasked' => [[], true],
        'missing' => [['open_dialogs' => true], false],
    ]);

    it('refuses a size, theme or device that does not exist', function (array $arguments) {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput());

        callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id, ...$arguments])
            ->assertHasErrors();

        Process::assertNothingRan();
    })->with([
        'width' => [['width' => '2/3']],
        'theme' => [['theme' => 'sepia']],
        'device' => [['device' => 'tablet']],
        'open_dialogs' => [['open_dialogs' => 'yes']],
    ]);

    it('passes on what is wrong with the layout and how to go on', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput([
            'diagnostics' => [['kind' => 'text_truncated', 'message' => 'Shows 200px of 340px of text.', 'element' => 'p.truncate "Una descripción"']],
            'html' => str_repeat('<p>x</p>', 10),
            'truncated' => true,
        ]));

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id, 'device' => 'desktop'])->assertOk());

        expect($json['rendered'])->toBeTrue()
            ->and($json['renders']['desktop']['diagnostics'][0]['kind'])->toBe('text_truncated')
            ->and($json['renders']['desktop']['html_truncated'])->toBeTrue()
            ->and($json['next'])->toContain('Fix the diagnostics on desktop', 'The html of desktop was cut short')
            ->not->toContain('On the phone');
    });

    it('keeps each device\'s diagnostics apart and points at the phone\'s', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput(), byDevice: ['phone' => [
            'diagnostics' => [['kind' => 'too_wide', 'message' => 'The content is 420px wide but the cell is 342px: the right 78px is cut off.']],
            'console' => [['type' => 'warning', 'text' => 'phone only']],
        ]]);

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id])->assertOk());

        expect($json['renders']['desktop']['diagnostics'])->toBe([])
            ->and($json['renders']['desktop']['console'])->toBe([])
            ->and(array_column($json['renders']['phone']['diagnostics'], 'kind'))->toBe(['too_wide'])
            ->and($json['renders']['phone']['console'][0]['text'])->toBe('phone only')
            ->and($json['next'])->toContain('Fix the diagnostics on phone', 'On the phone the widget is one narrow column');
    });

    it('answers with the error the widget threw, its stack readable', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput([
            'status' => 'crashed',
            'errors' => [[
                'phase' => 'render',
                'message' => "Cannot read properties of undefined (reading 'length')",
                'stack' => "TypeError: Cannot read properties of undefined\n    at B (data:text/javascript;base64,aW1wb3J0:3:15)",
                'componentStack' => null,
            ]],
        ]));

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id])->assertOk());

        expect($json['rendered'])->toBeFalse()
            ->and($json['renders']['phone']['status'])->toBe('crashed')
            ->and($json['renders']['phone']['errors'][0]['stack'])->toContain('at B (widget.js:3:15)')
            ->and($json['next'])->toContain('did not draw on desktop and phone');
    });

    it('says the widget never finished drawing when the browser gave up waiting', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        // The phone finished; the desktop never did.
        Process::fake(function (PendingProcess $process) {
            return Process::result((string) json_encode(['renders' => [
                ['device' => 'desktop', 'timed_out' => true, 'console' => []],
                ['device' => 'phone', ...drawnWidgetOutput()],
            ]]));
        });

        $json = dashboardToolJson(callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id])->assertOk());

        expect($json['rendered'])->toBeFalse()
            ->and($json['renders']['desktop']['status'])->toBe('timeout')
            ->and($json['renders']['desktop']['html'])->toBeNull()
            ->and($json['renders']['desktop']['errors'][0]['phase'])->toBe('timeout')
            ->and($json['renders']['phone']['rendered'])->toBeTrue()
            ->and($json['next'])->toContain('did not draw on desktop:');
    });

    it('reports a broken browser to us and tells the agent it is on our side', function () {
        Exceptions::fake();
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, [], exitCode: 1, errorOutput: "browserType.launch: Executable doesn't exist");

        callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id])
            ->assertHasErrors(['The widget could not be drawn because of an error on our side.']);

        Exceptions::assertReported(fn (RuntimeException $exception): bool => str_contains($exception->getMessage(), "Executable doesn't exist"));
    });

    it('tells the agent to wait while another render of the user holds the browser', function () {
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput());
        $held = Cache::lock("widget-render:user:{$user->id}", 60);
        $held->get();

        try {
            callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id])
                ->assertHasErrors(['Another of this user\'s widgets is being drawn']);
        } finally {
            $held->release();
        }

        Process::assertNothingRan();
    });

    it('tells the agent to try again when every browser slot is taken', function () {
        config(['widgets.renderer.concurrency' => 1]);
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        fakeRenderBrowser($this, drawnWidgetOutput());
        $held = Cache::lock('widget-render:slot:1', 60);
        $held->get();

        try {
            callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id])
                ->assertHasErrors(['Too many widgets are being drawn right now']);
        } finally {
            $held->release();
        }

        Process::assertNothingRan();
        // The user's own lock went with the refusal: the next render runs.
        callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id])->assertOk();
    });

    it('reports a preview that was never built, without starting a browser', function () {
        Exceptions::fake();
        $this->mock(WidgetPreview::class)->shouldReceive('document')->andReturn(null);
        $user = User::factory()->create();
        $widget = savedMcpWidget($user);
        Process::fake();

        callDashboardTool($user, RenderWidget::class, ['widget_id' => $widget->id])
            ->assertHasErrors(['an error on our side']);

        Process::assertNothingRan();
        Exceptions::assertReported(fn (RuntimeException $exception): bool => str_contains($exception->getMessage(), 'not built'));
    });
});

describe('preview app', function () {
    it('is linked from the widget tools', function () {
        foreach ([CreateWidget::class, UpdateWidget::class, GetWidget::class] as $tool) {
            expect((new $tool)->toArray()['_meta']['ui']['resourceUri'])->toBe('ui://whisper-money/widget-preview');
        }
    });

    it('serves the whole preview inline, as an MCP App', function () {
        $directory = public_path('build/widget-preview');
        $built = is_dir($directory);
        $files = ['widget-preview.js' => 'const end = "</script>"; document.title = "preview";', 'widget-preview.css' => '.wm-widget{container-type:inline-size}'];

        if (! $built) {
            mkdir($directory, recursive: true);

            foreach ($files as $file => $contents) {
                file_put_contents("{$directory}/{$file}", $contents);
            }
        }

        try {
            $response = WhisperMoneyServer::actingAs(User::factory()->create())->resource(WidgetPreview::class);
            $result = (fn (): array => $this->response->toArray()['result'])->call($response);
            $content = $result['contents'][0];

            expect($content['uri'])->toBe('ui://whisper-money/widget-preview')
                ->and($content['mimeType'])->toBe('text/html;profile=mcp-app')
                ->and($content['_meta']['ui']['prefersBorder'])->toBeTrue()
                ->and($content['text'])->toStartWith('<!DOCTYPE html>')
                ->toContain('<div id="widget-preview"></div>', '<script type="module">', 'createMcpApp', '.wm-widget')
                // The MCP SDK's and the preview's own: none inside the inlined code.
                ->and(substr_count(strtolower($content['text']), '</script>'))->toBe(2);
        } finally {
            if (! $built) {
                foreach (array_keys($files) as $file) {
                    unlink("{$directory}/{$file}");
                }

                rmdir($directory);
            }
        }
    });
});

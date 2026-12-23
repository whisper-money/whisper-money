<?php

/*
 * What the MCP dashboard and widget tools answer and leave in the database, for
 * `mcp_write_tools_parity.rs`: random users (on the paid plan, off it, and the two shared accounts)
 * with dashboards, widgets and money of their own, and a stranger with theirs, whose assistant calls
 * each tool with random arguments, some of them spoiled. The compiler is the real one; the browser
 * of `render_widget` is `fake-widget-browser.mjs`, and the preview's build two short files.
 *
 * Each call keeps the rows it wrote, read by the query in `state`, with every id it made up as `new`,
 * and what it handed to the widget preview. `compiled` is what Bun printed for each source compiled, so
 * the Rust test can stand in for it.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/mcp-dashboard-tools-by-php.php \
 *         > rust/tests/fixtures/mcp-dashboard-tools-by-php.json
 */

use App\Enums\SystemWidget;
use App\Enums\WidgetOrigin;
use App\Models\Account;
use App\Models\Category;
use App\Models\Dashboard;
use App\Models\DashboardWidget;
use App\Models\Label;
use App\Models\User;
use App\Models\WidgetDefinition;
use App\Services\Widgets\WidgetDefinitionService;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\File;
use Illuminate\Support\Facades\Process;
use Illuminate\Support\Str;
use Laravel\Pennant\Feature;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261225);
config(['app.debug' => false, 'app.url' => 'http://localhost', 'cache.default' => 'array', 'subscriptions.enabled' => true, 'monthly_summary.node_binary' => __DIR__.'/fake-widget-browser.mjs']);

$public = sys_get_temp_dir().'/wm-widget-preview-'.Str::random(8);
File::ensureDirectoryExists($public.'/build/widget-preview');
File::put($public.'/build/widget-preview/widget-preview.js', 'const end = "</script>";');
File::put($public.'/build/widget-preview/widget-preview.css', '.wm-widget{}');
$app->usePublicPath($public);

const STATE = [
    'months' => ['type' => 'array', 'of' => 'string'],
    'rent' => ['type' => 'number', 'default' => 2.0],
    'open' => ['type' => 'boolean'],
    'notes' => ['type' => 'record', 'of' => 'string'],
];

$source = fn (string $text): string => <<<TSX
    import { useWidgetData } from '@whisper-money/widget-sdk';

    export default function Widget() {
        const { accounts } = useWidgetData();

        return <p className="text-sm">{$text} {accounts.data.length}</p>;
    }
    TSX;
$compiledSources = [];
$badSources = ['', '   ', 'export default 5;', "import fs from 'fs';\nexport default function W() { return <p>x</p>; }", 'export default function W() { return <p', "export default function W() { fetch('/x'); return <iframe className=\"nope\" />; }"];
$manifest = function () use ($pick, $maybe): array {
    $data = ['accounts' => ['endpoint' => 'GET /accounts', ...($maybe(30) ? ['params' => []] : [])]];
    if ($maybe(40)) {
        $data['later'] = ['endpoint' => $pick(['GET /categories', 'GET /labels']), 'lazy' => true];
    }
    if ($maybe(25)) {
        $data['refused'] = ['endpoint' => 'GET /transactions', 'params' => ['from' => 'not-a-date'], ...($maybe(40) ? ['lazy' => true] : [])];
    }

    return [
        'name' => $pick(['Ñu "x"', 'Casa/Hogar', 'mid ☕', 'Súper']).' '.mt_rand(1, 9999),
        'size' => $pick([
            ['width' => '1/2', 'height' => 'm', 'allowed_widths' => ['1/2', '1/1']],
            ['width' => '1/3', 'height' => 'l'],
            ['width' => '1/1', 'height' => 'a', 'allowed_heights' => ['a', 'm']],
        ]),
        ...($maybe(30) ? ['frame' => $pick(['card', 'none'])] : []),
        'data' => $data,
        ...($maybe(70) ? ['state' => array_filter(STATE, fn (): bool => $maybe(75)) ?: ['open' => STATE['open']]] : []),
    ];
};
$badManifest = fn (): mixed => $pick([null, '', [], [1], 'text', 5, new stdClass, ['name' => 'x'], [...$manifest(), 'size' => ['width' => '2/3', 'height' => 'm']],
    [...$manifest(), 'data' => ['accounts' => ['endpoint' => 'POST /accounts']]], [...$manifest(), 'extra' => 1], [...$manifest(), 'state' => ['a' => ['type' => 'date']]]]);
$stateValues = [
    'months' => [['2026-08'], [], ['a', 'b'], [1], 'x', null], 'rent' => [950, 2.0, 1.5, -3, '7', null], 'open' => [true, false, 1, null],
    'notes' => [['2026-08' => 'é/x'], new stdClass, ['0' => 'a'], [], ['a' => 5]], 'nope' => [1],
];

$seed = function (User $user) use ($pick, $maybe, $manifest, $source): void {
    $owned = ['user_id' => $user->id, 'space_id' => $user->activeSpace()->id];
    foreach (range(1, mt_rand(1, 3)) as $index) {
        Account::factory()->create([...$owned, 'name' => "Account {$index}", 'deleted_at' => $maybe(15) ? now() : null]);
        Category::factory()->create([...$owned, 'name' => "Category é/{$index}", 'deleted_at' => $maybe(15) ? now() : null]);
        Label::factory()->create([...$owned, 'name' => "Label {$index}", 'deleted_at' => $maybe(15) ? now() : null, 'archived_at' => $maybe(20) ? now() : null]);
    }
    $widgets = [];
    foreach (range(1, 3) as $index) {
        $widget = app(WidgetDefinitionService::class)->create($user, $manifest(), $source("Own {$index}"), $pick(WidgetOrigin::cases()));
        if (isset($widget->manifest['state']['rent']) && $maybe(70)) {
            $widget = app(WidgetDefinitionService::class)->setState($widget, ['rent' => 950]);
        }
        if ($maybe(50)) {
            $widget->forceFill(['last_error' => [
                'revision' => 1, 'phase' => 'render', 'message' => 'x is undefined é/',
                'stack' => $pick([null, "Error: x\n    at W (data:text/javascript;base64,aW1w/b3J0:9:1)".str_repeat("\n    at y", 12)]),
                'component_stack' => $pick([null, "\n    at W"]),
            ], 'last_error_at' => now()->subHour()])->save();
        }
        $widgets[] = $widget;
    }
    foreach (range(0, 1) as $position) {
        $dashboard = Dashboard::factory()->for($user)->create(['name' => "Board é/{$position}", 'position' => $position]);
        DashboardWidget::factory()->for($dashboard)->system($pick(SystemWidget::cases()))->create(['position' => 0]);
        foreach (range(1, mt_rand(1, 3)) as $at) {
            $widget = $pick($widgets);
            $size = $widget->defaultSize();
            DashboardWidget::factory()->for($dashboard)->create(['system_widget' => null, 'widget_definition_id' => $widget->id, 'position' => $at, 'width' => $size['width'], 'height' => $size['height'], 'config' => null]);
        }
        if ($position === 1 && $maybe(60)) {
            $user->forceFill(['default_dashboard_id' => $dashboard->id])->save();
        }
    }
};

$ask = function (string $token, string $tool, array $arguments): array {
    Cache::flush();
    app('auth')->forgetGuards();
    Feature::flushCache();
    $body = json_encode(['jsonrpc' => '2.0', 'id' => 1, 'method' => 'tools/call', 'params' => ['name' => $tool, 'arguments' => $arguments === [] ? new stdClass : $arguments]], JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
    $response = app(Kernel::class)->handle(Request::create('/mcp', 'POST', [], [], [], [
        'CONTENT_TYPE' => 'application/json', 'HTTP_ACCEPT' => 'application/json, text/event-stream', 'HTTP_AUTHORIZATION' => 'Bearer '.$token,
    ], $body));
    $answer = json_decode((string) $response->getContent(), flags: JSON_THROW_ON_ERROR);

    return [
        'tool' => $tool, 'body' => $body, 'text' => $answer->result->content[0]->text ?? $answer->error->message,
        'failed' => $answer->result->isError ?? null, 'meta' => json_encode($answer->result->_meta ?? null, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES),
    ];
};

/** Every row a write may touch, as one query of `table` and its JSON `row`. */
$stateQuery = function (array $userIds): string {
    $in = "('".implode("', '", $userIds)."')";
    $where = [
        'dashboards' => "user_id IN {$in}", 'widget_definitions' => "user_id IN {$in}", 'users' => "id IN {$in}",
        'dashboard_widgets' => "dashboard_id IN (SELECT id FROM dashboards WHERE user_id IN {$in})",
        'widget_revisions' => "widget_definition_id IN (SELECT id FROM widget_definitions WHERE user_id IN {$in})",
        'mcp_tool_calls' => "user_id IN {$in}", 'api_requests' => "user_id IN {$in}",
    ];
    $queries = [];
    foreach ($where as $table => $condition) {
        $columns = $table === 'users' ? ['id', 'default_dashboard_id'] : DB::table('information_schema.columns')->where('table_schema', DB::getDatabaseName())->where('table_name', $table)->orderBy('ordinal_position')->pluck('COLUMN_NAME')
            ->reject(fn (string $column): bool => $table === 'mcp_tool_calls' && $column === 'id')->all();
        $object = implode(', ', array_map(fn (string $column): string => "'{$column}', `{$column}`", $columns));
        $queries[] = "SELECT '{$table}' AS `table`, CAST(JSON_OBJECT({$object}) AS CHAR) AS `row` FROM {$table} WHERE {$condition}";
    }

    return implode(' UNION ALL ', $queries);
};

$worlds = [];
for ($index = 0; $index < 10; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    $now = CarbonImmutable::parse($pick(['2026-03-31 22:30:00', '2026-06-14 09:00:00', '2027-01-02 12:00:00']), 'UTC');
    Carbon::setTestNow($now);
    // The last three may not use the tools: no plan, and the shared accounts.
    $kind = ['free', 'demo', 'press'][$index - 7] ?? 'pro';
    [$user, $other] = User::factory()->count(2)->create(['currency_code' => $pick(['EUR', 'JPY']), 'timezone' => $pick(['UTC', 'Pacific/Auckland', 'America/Los_Angeles']), 'locale' => $pick(['en', 'es'])]);
    if ($kind !== 'free') {
        $user->subscriptions()->create(['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_status' => 'active', 'stripe_price' => 'price_factory']);
    }
    if (in_array($kind, ['demo', 'press'], true)) {
        $user->forceFill(['email' => config("app.{$kind}.email")])->save();
    }
    if ($maybe(50)) {
        $user->setting()->create(['chart_color_scheme' => 'neutral']);
    }
    $seed($user);
    $seed($other);
    if ($index === 6) {
        // As many as a user may keep.
        Dashboard::factory()->for($user)->count(18)->sequence(fn ($sequence): array => ['name' => "More {$sequence->index}", 'position' => $sequence->index + 2])->create();
    }
    $tokens = array_map(fn (array $abilities): string => $user->createToken('t', $abilities)->plainTextToken, [['mcp:read', 'mcp:write'], ['*'], ['mcp:read']]);

    $userIds = [$user->id, $other->id];
    $ids = fn (string $table, string $column = 'user_id'): array => DB::table($table)->whereIn($column, $userIds)->pluck('id')->all();
    $sql = array_values(array_filter([
        'SET FOREIGN_KEY_CHECKS = 0',
        $insert('users', 'id', $userIds), $insert('user_settings', 'user_id', $userIds), $insert('spaces', 'id', $ids('spaces', 'owner_id')),
        $insert('personal_access_tokens', 'tokenable_id', $userIds), $insert('subscriptions', 'user_id', $userIds),
        $insert('banks', 'id', DB::table('accounts')->whereIn('user_id', $userIds)->pluck('bank_id')->filter()->unique()->values()->all()),
        $insert('accounts', 'user_id', $userIds), $insert('categories', 'user_id', $userIds), $insert('labels', 'user_id', $userIds),
        $insert('widget_definitions', 'user_id', $userIds), $insert('widget_revisions', 'widget_definition_id', $ids('widget_definitions')),
        $insert('dashboards', 'user_id', $userIds), $insert('dashboard_widgets', 'dashboard_id', $ids('dashboards')),
        'SET FOREIGN_KEY_CHECKS = 1',
    ]));
    preg_match_all('/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/', implode($sql), $found);
    $known = array_flip($found[0]);
    $settle = fn (string $text): string => preg_replace_callback('/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/', fn (array $id): string => isset($known[$id[0]]) ? $id[0] : 'new', $text);
    $stateSql = $stateQuery($userIds);
    $state = fn (): array => array_map(fn (object $row): string => $row->table.' '.$settle($row->row), DB::select($stateSql));

    $id = function (string $table) use ($user, $other, $pick, $maybe): mixed {
        $of = fn (User $owner) => $table === 'dashboard_widgets'
            ? DB::table($table)->whereIn('dashboard_id', DB::table('dashboards')->where('user_id', $owner->id)->select('id'))
            : DB::table($table)->where('user_id', $owner->id);

        // Only rows that were there at first: Rust makes up ids of its own.
        return $maybe(90) ? $of($user)->where('created_at', '<=', DB::table('users')->where('id', $user->id)->value('created_at'))->orderBy('id')->pluck('id')->shuffle()->first()
            : $pick([$of($other)->orderBy('id')->value('id'), '01a00000-0000-7000-8000-000000000000', 'é/x', '', 5, null, ['x']]);
    };
    $size = fn (): array => $maybe(45) ? [] : array_filter(
        $pick([['width' => '1/2', 'height' => 'm'], ['width' => '1/1', 'height' => 'm'], ['width' => '1/3', 'height' => 'l'], ['width' => '1/1', 'height' => 'a'], ['width' => '2/3', 'height' => 'm'], ['width' => '1/2'], ['height' => 'l'], ['width' => 5, 'height' => ''], ['width' => null, 'height' => null]]),
        fn (): bool => true,
    );
    $tools = [...($index === 6 ? ['create_dashboard', 'create_dashboard'] : []), 'list_dashboards', 'get_widget', 'get_widget', 'render_widget', 'render_widget', 'render_widget', 'create_dashboard', 'create_widget', 'create_widget', 'update_widget', 'update_widget', 'update_widget', 'place_widget', 'place_widget', 'remove_widget', 'set_widget_state', 'set_widget_state'];

    $calls = [];
    $count = $kind === 'pro' ? 40 : 6;
    for ($call = 0; $call < $count; $call++) {
        $tool = $index === 0 && $call === 0 ? 'get_widget_sdk' : $pick($tools);
        $arguments = match ($tool) {
            'create_dashboard' => $maybe(90) ? ['name' => $pick(['Viajes é/', ' x ', '', str_repeat('é', 60), str_repeat('é', 61), 5, null, ['x']])] : [],
            'get_widget' => $maybe(95) ? ['widget_id' => $id('widget_definitions')] : [],
            'create_widget' => ['manifest' => $maybe(80) ? $manifest() : $badManifest(), ...($maybe(95) ? ['source' => $maybe(80) ? $source('New') : $pick([...$badSources, null, 5])] : [])],
            'update_widget' => ['widget_id' => $id('widget_definitions'), ...($maybe(60) ? ['manifest' => $maybe(80) ? $manifest() : $badManifest()] : []), ...($maybe(60) ? ['source' => $maybe(80) ? $source('Next') : $pick([...$badSources, null, 5])] : [])],
            'place_widget' => ['dashboard_id' => $id('dashboards'), 'widget_id' => $id('widget_definitions'), ...$size()],
            'remove_widget' => (function () use ($id, $maybe): array {
                $placement = $id('dashboard_widgets');
                $dashboard = is_string($placement) ? DB::table('dashboard_widgets')->where('id', $placement)->value('dashboard_id') : null;

                return ['dashboard_id' => $dashboard !== null && $maybe(90) ? $dashboard : $id('dashboards'), 'placement_id' => $placement];
            })(),
            'set_widget_state' => (function () use ($id, $pick, $maybe, $stateValues): array {
                $widget = $id('widget_definitions');
                $declared = is_string($widget) ? array_keys(WidgetDefinition::query()->find($widget)?->manifest['state'] ?? []) : [];
                $keys = $maybe(80) && $declared !== [] ? $declared : array_keys($stateValues);
                $values = [];
                foreach (range(1, mt_rand(1, 2)) as $_) {
                    $key = $pick($keys);
                    $values[$key] = $maybe(75) ? $stateValues[$key][0] : $pick($stateValues[$key]);
                }

                return ['widget_id' => $widget, ...($maybe(95) ? ['values' => $maybe(90) ? $values : $pick([[], null, 'x', ['a', 'b'], new stdClass])] : [])];
            })(),
            'render_widget' => ['widget_id' => $id('widget_definitions'), ...array_filter([
                'device' => $pick(['desktop', 'phone', 'both', '', $maybe(30) ? 'watch' : null]), 'theme' => $pick(['light', 'dark', $maybe(20) ? 'blue' : null]),
                'width' => $pick(['1/3', '1/2', '1/1', $maybe(20) ? '2/3' : null]), 'height' => $pick(['m', 'l', 'a', $maybe(20) ? 5 : null]), 'open_dialogs' => $pick([true, true, false, 1, '1', '0', $maybe(20) ? 'yes' : null]),
            ], fn (): bool => $maybe(45))],
            default => [],
        };
        $token = $maybe(90) ? $tokens[0] : $pick($tokens);

        // A minute apart, so a row written again shows in its `updated_at`.
        $at = $now->addMinutes($call + 1);
        Carbon::setTestNow($at);
        $before = $state();
        array_push($compiledSources, $arguments['source'] ?? null, ...DB::table('widget_definitions')->pluck('source')->all());
        $asked = $ask($token, $tool, $arguments);
        $after = $state();
        $wrote = array_values(array_diff($after, $before));
        sort($wrote);
        $dropped = array_values(array_diff($before, $after));
        sort($dropped);
        $calls[] = ['at' => $at->toIso8601ZuluString(), 'token' => $token, ...$asked, 'text' => $settle($asked['text']), 'meta' => $settle($asked['meta']), 'wrote' => $wrote, 'dropped' => $dropped, 'rows' => count($after)];
    }
    $worlds[] = ['sql' => $sql, 'state' => $stateSql, 'calls' => $calls];
    DB::rollBack();
}
File::deleteDirectory($public);

$compiled = [];
foreach (array_values(array_unique(array_filter($compiledSources, is_string(...)))) as $source) {
    $result = Process::path(base_path())->input(json_encode(['source' => $source]))->run([config('widgets.compiler.bun_binary'), base_path('scripts/widgets/compile-widget.ts')]);
    $compiled[] = ['source' => $source, 'exit_code' => $result->exitCode(), 'output' => $result->output()];
}

echo json_encode(['worlds' => $worlds, 'compiled' => $compiled], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

<?php

/*
 * What PHP answers when a user goes back to an earlier revision of their widgets, for
 * `widget_revisions_parity.rs`.
 *
 * - `scenarios`: an owner (on the paid plan, past the paywall without it, not even that, or the
 *   shared demo account), their widgets with revisions of random manifests and sources (valid,
 *   broken, refused by the compiler, too large), placed on a dashboard at sizes a revision may not
 *   admit, with state a revision may not declare, sometimes past the revisions kept; a stranger's
 *   widgets. Then random reverts, valid or not, as JSON or as an Inertia visit. Each step records
 *   the status, the redirect, the JSON body and the flashed errors; at the end, the rows.
 *   Sources and compiled modules are compared by their MD5, to keep this file small.
 * - `compiled`: what Bun printed for each source compiled, so the Rust test can stand in for it.
 *
 * It writes to a scratch database and rolls every scenario back. Regenerate from the repository
 * root, against a migrated scratch database, with Bun and the node modules installed:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/widget-revisions-by-php.php \
 *         > rust/tests/fixtures/widget-revisions-by-php.json
 */

use App\Models\Dashboard;
use App\Models\DashboardWidget;
use App\Models\User;
use App\Models\WidgetDefinition;
use App\Models\WidgetRevision;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Foundation\Http\Middleware\PreventRequestForgery;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Process;
use Illuminate\Support\Str;
use Inertia\Inertia;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();
// The shared accounts are only restricted off `local`.
$app->detectEnvironment(fn (): string => 'production');

config([
    'app.debug' => false, 'subscriptions.enabled' => true, 'session.driver' => 'array', 'cache.default' => 'array',
    'app.url' => 'http://localhost', 'app.demo.email' => 'demo@whisper.money',
]);

mt_srand(20261222);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};
$client->withoutMiddleware(PreventRequestForgery::class);

/** The rows of `$table` matching `$column IN $values`, as one INSERT, or null when there are none. */
$insert = function (string $table, string $column, array $values): ?string {
    $rows = $values === [] ? collect() : DB::table($table)->whereIn($column, $values)->get();
    if ($rows->isEmpty()) {
        return null;
    }
    $pdo = DB::getPdo();
    $columns = array_keys((array) $rows->first());
    $tuples = $rows->map(fn (object $row): string => '('.implode(', ', array_map(
        fn (string $column): string => $row->{$column} === null ? 'NULL' : $pdo->quote((string) $row->{$column}),
        $columns,
    )).')');

    return 'INSERT INTO `'.$table.'` (`'.implode('`, `', $columns).'`) VALUES '.$tuples->implode(', ');
};

require __DIR__.'/random-widget-manifest.php';

$sources = [
    'export default function Widget() { return <div>Hi</div>; }',
    "import { useWidgetData } from '@whisper-money/widget-sdk';\nexport default function Widget() { const { accounts } = useWidgetData(); return <div>{String(accounts?.status)}</div>; }",
    'export default function Widget() { return <div>; }',
    "import fs from 'fs';\nexport default function Widget() { return <div />; }",
    'const x = 1;',
    '// '.str_repeat('padding ', 7600)."\nexport default function Widget() { return <div />; }",
];

$scenarios = [];
$compiledSources = $sources;
for ($index = 0; $index < 40; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-06-15 10:00:00');

    $plan = $pick(['pro', 'pro', 'pro', 'pro', 'pro', 'free', 'unpaid', 'demo']);
    $factory = User::factory()->onboarded();
    $factory = match ($plan) {
        'pro', 'demo' => $factory->subscribed(),
        'free' => $factory->paywallSeen(),
        'unpaid' => $factory,
    };
    $user = $factory->create([
        'currency_code' => 'EUR', 'timezone' => 'UTC', 'locale' => 'en',
        ...($plan === 'demo' ? ['email' => 'demo@whisper.money'] : []),
    ]);
    $stranger = User::factory()->onboarded()->subscribed()->create();
    $dashboard = Dashboard::factory()->for($user)->create();

    $widgets = [];
    foreach ([$user, $user, $user, $stranger] as $owner) {
        if (! $maybe(85)) {
            continue;
        }
        $widget = WidgetDefinition::factory()->for($owner)->declaringState(['note' => ['type' => 'string'], 'months' => ['type' => 'array', 'of' => 'string']])->create([
            'state' => $maybe(50) ? ['note' => ['value' => 'kept', 'updated_at' => '2026-06-01T00:00:00+00:00'], 'months' => ['value' => ['2026-05'], 'updated_at' => '2026-06-01T00:00:00+00:00']] : null,
            'last_error' => $maybe(30) ? ['revision' => 1, 'phase' => 'render', 'message' => 'x', 'stack' => null, 'component_stack' => null] : null,
            'last_error_at' => $maybe(30) ? now()->subDay() : null,
        ]);
        $last = $maybe(5) ? mt_rand(50, 52) : mt_rand(2, 4);
        $first = max(2, $last - WidgetRevision::MAX_KEPT + 1);
        foreach (range($first, $last) as $number) {
            $revisionManifest = $manifest("Rev {$number}");
            if ($maybe(50)) {
                $revisionManifest['state'] = $pick([['note' => ['type' => 'string']], ['note' => ['type' => 'number']], ['months' => ['type' => 'array', 'of' => 'string'], 'pinned' => ['type' => 'boolean']]]);
            }
            WidgetRevision::factory()->for($widget)->create([
                'number' => $number, 'manifest' => $revisionManifest, 'source' => $maybe(75) ? $sources[mt_rand(0, 1)] : ($maybe(88) ? $sources[mt_rand(2, 4)] : $sources[5]),
                'created_at' => now()->subDays($last - $number + 1),
            ]);
        }
        if ($maybe(20)) {
            WidgetRevision::query()->where('widget_definition_id', $widget->id)->where('number', 1)->delete();
        }
        $widget->forceFill(['revision' => $last])->save();
        if ($owner->is($user) && $maybe(70)) {
            DashboardWidget::factory()->for($dashboard)->create([
                'system_widget' => null, 'widget_definition_id' => $widget->id, 'width' => $pick($widths), 'height' => $pick($heights),
            ]);
        }
        $widgets[] = $widget->fresh();
    }
    Carbon::setTestNow('2026-06-15 10:05:00');

    $userIds = [$user->id, $stranger->id];
    $definitionIds = WidgetDefinition::query()->whereIn('user_id', $userIds)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds),
        $insert('subscriptions', 'user_id', $userIds),
        $insert('dashboards', 'user_id', $userIds),
        $insert('widget_definitions', 'id', $definitionIds),
        $insert('widget_revisions', 'widget_definition_id', $definitionIds),
        $insert('dashboard_widgets', 'dashboard_id', [$dashboard->id]),
    ]));

    $own = array_values(array_filter($widgets, fn ($widget) => $widget->user_id === $user->id));
    $steps = [];
    foreach (range(1, mt_rand(3, 8)) as $number) {
        $widget = $own !== [] && $maybe(85) ? $pick($own) : ($widgets !== [] && $maybe(70) ? $pick($widgets) : null);
        $id = $widget?->id ?? $pick([(string) Str::uuid(), 'not-a-uuid']);
        $numbers = $widget === null ? [1] : WidgetRevision::query()->where('widget_definition_id', $widget->id)->pluck('number')->all();
        $payload = $maybe(95) ? ['revision' => $maybe(80) ? $pick($numbers) : $pick([1, 99, 0, -1, '2', ' 3 ', 2.5, true, 'abc', null, '', [1], 5_000_000_000])] : [];
        $as = $pick(['json', 'inertia']);
        $headers = $as === 'json'
            ? ['Accept' => 'application/json']
            : ['Accept' => 'text/html, application/xhtml+xml', 'X-Inertia' => 'true', 'X-Inertia-Version' => (string) Inertia::getVersion(), 'X-Requested-With' => 'XMLHttpRequest'];

        app('session.store')->flush();
        $client->flushHeaders()->actingAs($user->fresh());
        $response = $client->withHeaders([...$headers, 'Referer' => 'http://localhost/dashboard'])->json('POST', "/widgets/{$id}/revert", $payload, $headers);
        $errors = app('session.store')->get('errors')?->getBag('default')->getMessages();
        $location = $response->headers->get('Location');
        $steps[] = [
            'uri' => "/widgets/{$id}/revert", 'payload' => $payload, 'as' => $as,
            'status' => $response->getStatusCode(),
            'location' => $location === null ? null : preg_replace('#^https?://[^/]+#', '', $location),
            'body' => str_contains((string) $response->headers->get('Content-Type'), 'json') ? json_decode($response->getContent()) : null,
            'errors' => $errors ?: null,
        ];
    }

    $json = fn (?string $text) => $text === null ? null : json_decode($text);
    $tables = [
        'widget_definitions' => DB::table('widget_definitions')->whereIn('user_id', $userIds)->orderBy('id')
            ->get(['id', 'name', 'manifest', DB::raw('MD5(source) AS source'), DB::raw('MD5(compiled_js) AS compiled_js'), 'state', 'revision', 'last_error', 'last_error_at', 'updated_at'])
            ->map(fn (object $row) => [...(array) $row, 'manifest' => $json($row->manifest), 'state' => $json($row->state), 'last_error' => $json($row->last_error)]),
        'widget_revisions' => DB::table('widget_revisions')->whereIn('widget_definition_id', $definitionIds)->orderBy('widget_definition_id')->orderBy('number')
            ->get(['widget_definition_id', 'number', 'manifest', DB::raw('MD5(source) AS source'), DB::raw('MD5(compiled_js) AS compiled_js'), 'created_via', 'restored_from', 'created_at'])
            ->map(fn (object $row) => [...(array) $row, 'manifest' => $json($row->manifest)]),
        'dashboard_widgets' => DB::table('dashboard_widgets')->where('dashboard_id', $dashboard->id)->orderBy('id')->get(['id', 'width', 'height', 'updated_at']),
    ];
    array_push($compiledSources, ...DB::table('widget_revisions')->whereIn('widget_definition_id', $definitionIds)->pluck('source')->all());
    $scenarios[] = ['user' => $user->id, 'plan' => $plan, 'sql' => $sql, 'steps' => $steps, 'tables' => $tables];
    DB::rollBack();
}

// What Bun prints for each source, for the Rust test to stand in for it.
$compiled = [];
foreach (array_values(array_unique($compiledSources)) as $source) {
    $result = Process::path(base_path())->input(json_encode(['source' => $source]))->run([config('widgets.compiler.bun_binary'), base_path('scripts/widgets/compile-widget.ts')]);
    $compiled[] = ['source' => $source, 'exit_code' => $result->exitCode(), 'output' => $result->output()];
}

echo json_encode(['scenarios' => $scenarios, 'compiled' => $compiled], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR), "\n";

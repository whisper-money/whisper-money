<?php

/*
 * What PHP answers to random sequences of dashboard writes, for `dashboards_parity.rs`. Each
 * scenario is an owner (on the paid plan, past the paywall without it, or not even that), their
 * dashboards with system and user widgets of every size and frame, the user widgets they wrote
 * (manifests that admit some sizes, revisions), maybe a default dashboard, and a stranger with
 * dashboards and widgets of their own. Then a random sequence of what the owner sends: create,
 * rename, delete and reorder dashboards, pick the default, place, resize, remove and reorder
 * widgets, valid or not (wrong types, missing fields, another user's rows, unknown ids), as JSON
 * or as an Inertia visit. Each step records the status, where it redirects, the JSON body or the
 * errors it flashed; after each step, the dashboard page's own props; and at the end, the rows.
 * Rows a step creates are labelled by order. It writes to a scratch database and rolls every
 * scenario back. Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/dashboards-by-php.php \
 *         > rust/tests/fixtures/dashboards-by-php.json
 */

use App\Enums\SystemWidget;
use App\Models\Dashboard;
use App\Models\DashboardWidget;
use App\Models\User;
use App\Models\WidgetDefinition;
use App\Models\WidgetRevision;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Foundation\Http\Middleware\PreventRequestForgery;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;
use Inertia\Inertia;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config(['app.debug' => false, 'subscriptions.enabled' => true, 'session.driver' => 'array', 'app.url' => 'http://localhost']);
URL::forceRootUrl('http://localhost');

mt_srand(20261220);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};
// As in the test suite, which runs without the CSRF check.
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

$widths = ['1/3', '1/2', '1/1'];
$heights = ['m', 'l', 'a'];
$subset = function (array $from) use ($pick): array {
    $picked = array_values(array_filter($from, fn () => mt_rand(0, 1) === 1));

    return $picked === [] ? [$pick($from)] : $picked;
};
$manifest = function (string $name) use ($pick, $maybe, $widths, $heights, $subset): array {
    $size = ['width' => $pick($widths), 'height' => $pick(['m', 'l', 'a'])];
    if ($maybe(60)) {
        $size['allowed_widths'] = $subset($widths);
    }
    if ($maybe(50)) {
        $size['allowed_heights'] = $subset($heights);
    }
    $manifest = ['name' => $name, 'size' => $size, 'data' => ['accounts' => ['endpoint' => 'GET /accounts']]];
    if ($maybe(30)) {
        $manifest['frame'] = $pick(['none', 'card']);
    }
    if ($maybe(30)) {
        $manifest['state'] = ['pinned' => ['type' => 'string', 'default' => 'x'], 'hidden' => ['type' => 'record']];
    }

    return $manifest;
};

/** Dashboards, with system and user widgets on them, for `$user`. */
$furnish = function (User $user, int $dashboards) use ($pick, $maybe, $widths, $heights, $manifest): array {
    $definitions = [];
    foreach (range(1, mt_rand(0, 4)) as $count) {
        if ($count > 0 && $maybe(85)) {
            $name = $pick(['Rent tracker', 'Coffee', 'Holidays', 'Ñandú ✓']).' '.$count;
            $definition = WidgetDefinition::factory()->for($user)->create(['name' => $name, 'manifest' => $manifest($name)]);
            if ($maybe(40)) {
                WidgetRevision::factory()->for($definition)->create(['number' => 2]);
                $definition->forceFill(['revision' => 2])->save();
            }
            $definitions[] = $definition;
        }
    }
    $made = [];
    foreach (range(1, $dashboards) as $index) {
        if ($index > $dashboards) {
            break;
        }
        $dashboard = Dashboard::factory()->for($user)->create(['position' => mt_rand(0, 6), 'name' => $pick(['Spending', 'Home', 'Travel', 'Wealth']).' '.$index]);
        $made[] = $dashboard;
        $placed = [];
        foreach (range(1, mt_rand(0, 6)) as $count) {
            if ($count === 0) {
                continue;
            }
            $position = mt_rand(0, 5);
            if ($definitions !== [] && $maybe(40)) {
                DashboardWidget::factory()->for($dashboard)->create([
                    'system_widget' => null, 'widget_definition_id' => $pick($definitions)->id,
                    'width' => $pick($widths), 'height' => $pick($heights), 'position' => $position,
                ]);
            } else {
                $widget = $pick(SystemWidget::cases());
                if (in_array($widget, $placed, true)) {
                    continue;
                }
                $placed[] = $widget;
                $size = $widget->defaultSize();
                DashboardWidget::factory()->for($dashboard)->create([
                    'system_widget' => $widget, 'width' => $maybe(30) ? $pick($widths) : $size['width'],
                    'height' => $size['height'], 'position' => $position,
                ]);
            }
        }
    }

    return ['dashboards' => $made, 'definitions' => $definitions];
};

$scenarios = [];
for ($index = 0; $index < 45; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-06-15 10:00:00');

    $plan = $pick(['pro', 'pro', 'pro', 'free', 'unpaid']);
    $factory = User::factory()->onboarded();
    $factory = match ($plan) {
        'pro' => $factory->subscribed(),
        'free' => $factory->paywallSeen(),
        'unpaid' => $factory,
    };
    $user = $factory->create(['currency_code' => 'EUR', 'timezone' => 'UTC', 'locale' => 'en']);
    $stranger = User::factory()->onboarded()->subscribed()->create();
    $full = $maybe(10);
    $own = $furnish($user, $full ? Dashboard::MAX_PER_USER : mt_rand(0, 4));
    if ($own['dashboards'] !== [] && $maybe(10)) {
        // A dashboard one widget away from full.
        $crowded = $pick($own['dashboards']);
        DashboardWidget::factory()->for($crowded)->count(Dashboard::MAX_WIDGETS - $crowded->widgets()->count() - mt_rand(0, 1))
            ->create(['system_widget' => null, 'widget_definition_id' => null]);
    }
    $foreign = $furnish($stranger, mt_rand(1, 2));
    if ($own['dashboards'] !== [] && $maybe(40)) {
        $user->forceFill(['default_dashboard_id' => $pick($own['dashboards'])->id])->save();
    }

    $userIds = [$user->id, $stranger->id];
    $dashboardIds = Dashboard::query()->whereIn('user_id', $userIds)->pluck('id')->all();
    $definitionIds = WidgetDefinition::query()->whereIn('user_id', $userIds)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds),
        $insert('subscriptions', 'user_id', $userIds),
        $insert('widget_definitions', 'id', $definitionIds),
        $insert('widget_revisions', 'widget_definition_id', $definitionIds),
        $insert('dashboards', 'id', $dashboardIds),
        $insert('dashboard_widgets', 'dashboard_id', $dashboardIds),
    ]));
    $sql[] = "UPDATE `users` SET `default_dashboard_id` = ".($user->default_dashboard_id === null ? 'NULL' : "'{$user->default_dashboard_id}'")." WHERE `id` = '{$user->id}'";

    // Ids the steps create, labelled by the order they showed up in.
    $labels = [];
    $known = fn (): array => [
        ...Dashboard::query()->whereIn('user_id', $userIds)->pluck('id')->all(),
        ...DashboardWidget::query()->whereIn('dashboard_id', Dashboard::query()->whereIn('user_id', $userIds)->select('id'))->pluck('id')->all(),
    ];
    $seen = $known();
    $label = function () use (&$labels, &$seen, $known): void {
        foreach (array_diff($known(), $seen) as $id) {
            $labels[$id] = 'new'.count($labels);
        }
        $seen = $known();
    };

    $ownDashboards = fn () => Dashboard::query()->where('user_id', $user->id)->orderBy('id')->pluck('id')->all();
    $foreignDashboards = fn () => Dashboard::query()->where('user_id', $stranger->id)->orderBy('id')->pluck('id')->all();
    $widgetsOf = fn (string $dashboardId) => DashboardWidget::query()->where('dashboard_id', $dashboardId)->orderBy('id')->pluck('id')->all();
    $ownDefinitions = fn () => WidgetDefinition::query()->where('user_id', $user->id)->orderBy('id')->pluck('id')->all();
    $foreignDefinitions = fn () => WidgetDefinition::query()->where('user_id', $stranger->id)->orderBy('id')->pluck('id')->all();

    $junk = fn () => $pick([null, '', '   ', 7, 0, true, 'abc', ['x'], (string) Str::uuid(), Str::upper((string) Str::uuid())]);
    $aDashboard = function () use ($ownDashboards, $foreignDashboards, $maybe, $pick): string {
        $own = $ownDashboards();
        if ($own !== [] && $maybe(75)) {
            return $pick($own);
        }

        return $maybe(70) ? $pick($foreignDashboards()) : $pick([(string) Str::uuid(), 'not-a-uuid']);
    };
    $aList = function (array $ids, int $max) use ($pick, $maybe, $junk, $foreignDashboards): mixed {
        $roll = mt_rand(1, 100);
        if ($roll <= 5) {
            return $junk();
        }
        if ($roll <= 8) {
            return array_map(fn () => (string) Str::uuid(), range(0, $max));
        }
        shuffle($ids);
        $list = $maybe(80) ? $ids : array_slice($ids, 0, mt_rand(0, count($ids)));
        if ($maybe(20)) {
            $list[] = $maybe(50) ? $pick($foreignDashboards()) : $junk();
        }
        if ($list !== [] && $maybe(10)) {
            $list[] = $list[0];
        }
        if ($maybe(5)) {
            $list = array_combine(array_map(fn ($i) => 'k'.$i, array_keys($list)), $list) ?: [];
        }

        return $list;
    };
    $aSize = function (bool $required) use ($pick, $maybe, $widths, $heights, $junk): array {
        if (! $required && $maybe(40)) {
            return [];
        }
        $size = ['width' => $maybe(90) ? $pick($widths) : $pick(['1/4', 'full', $junk()]), 'height' => $maybe(90) ? $pick($heights) : $pick(['xl', $junk()])];
        if ($maybe(10)) {
            unset($size[$pick(['width', 'height'])]);
        }

        return $size;
    };

    $steps = [];
    foreach (range(1, mt_rand(8, 20)) as $number) {
        $roll = mt_rand(1, 100);
        $dashboard = $aDashboard();
        $widgets = Str::isUuid($dashboard) ? $widgetsOf($dashboard) : [];
        $aWidget = fn () => $widgets !== [] && $maybe(85) ? $pick($widgets) : $pick([
            ...array_merge(...array_map($widgetsOf, $foreignDashboards())), (string) Str::uuid(),
        ]);
        $payload = [];
        if ($roll <= 15) {
            [$method, $uri] = ['POST', '/dashboards'];
            $payload = $maybe(90) ? ['name' => $maybe(80) ? $pick(['Spending', '  Trimmed  ', 'Ñandú ✓', str_repeat('x', 60), str_repeat('y', 61)]) : $junk()] : [];
        } elseif ($roll <= 25) {
            [$method, $uri] = ['PATCH', "/dashboards/{$dashboard}"];
            $payload = $maybe(90) ? ['name' => $maybe(80) ? $pick(['Renamed', 'Home', str_repeat('z', 61)]) : $junk()] : [];
        } elseif ($roll <= 32) {
            [$method, $uri] = ['DELETE', "/dashboards/{$dashboard}"];
        } elseif ($roll <= 40) {
            [$method, $uri] = ['PATCH', '/dashboards/reorder'];
            $payload = $maybe(95) ? ['ids' => $aList($ownDashboards(), Dashboard::MAX_PER_USER)] : [];
        } elseif ($roll <= 48) {
            [$method, $uri] = ['PUT', '/dashboards/default'];
            $payload = $maybe(90) ? ['dashboard_id' => $maybe(70) ? ($maybe(80) ? $aDashboard() : null) : $junk()] : [];
        } elseif ($roll <= 72) {
            [$method, $uri] = ['POST', "/dashboards/{$dashboard}/widgets"];
            $definitions = $ownDefinitions();
            $kind = mt_rand(1, 100);
            if ($kind <= 45) {
                $payload['system_widget'] = $maybe(90) ? $pick(SystemWidget::cases())->value : $pick(['crypto-ticker', $junk()]);
            } elseif ($kind <= 85) {
                $payload['widget_definition_id'] = $definitions !== [] && $maybe(80)
                    ? ($maybe(90) ? $pick($definitions) : Str::upper($pick($definitions)))
                    : $pick([...$foreignDefinitions(), $junk()]);
            } elseif ($kind <= 92) {
                $payload['system_widget'] = $pick(SystemWidget::cases())->value;
                $payload['widget_definition_id'] = $definitions !== [] ? $pick($definitions) : $junk();
            }
            // Blank fields next to the one that names the widget.
            if ($maybe(10)) {
                $payload[$pick(['system_widget', 'widget_definition_id', 'width', 'height'])] ??= $pick([null, '']);
            }
            $payload += $aSize(false);
        } elseif ($roll <= 84) {
            [$method, $uri] = ['PATCH', "/dashboards/{$dashboard}/widgets/".$aWidget()];
            $payload = $aSize(true);
        } elseif ($roll <= 92) {
            [$method, $uri] = ['DELETE', "/dashboards/{$dashboard}/widgets/".$aWidget()];
        } else {
            [$method, $uri] = ['PATCH', "/dashboards/{$dashboard}/widgets/reorder"];
            $payload = $maybe(95) ? ['ids' => $aList($widgets, Dashboard::MAX_WIDGETS)] : [];
        }
        $as = $pick(['json', 'inertia']);
        $headers = $as === 'json'
            ? ['Accept' => 'application/json']
            : ['Accept' => 'text/html, application/xhtml+xml', 'X-Inertia' => 'true', 'X-Inertia-Version' => (string) Inertia::getVersion(), 'X-Requested-With' => 'XMLHttpRequest'];

        app('session.store')->flush();
        $client->flushHeaders()->actingAs($user->fresh());
        $response = $client->withHeaders([...$headers, 'Referer' => 'http://localhost/dashboard?dashboard=from'])
            ->json($method, $uri, $payload, $headers);
        $errors = app('session.store')->get('errors')?->getBag('default')->getMessages();
        $location = $response->headers->get('Location');
        $step = [
            'method' => $method, 'uri' => $uri, 'asked' => $dashboard, 'payload' => $payload, 'as' => $as,
            'status' => $response->getStatusCode(),
            'location' => $location === null ? null : Str::after($location, 'http://localhost'),
            'body' => str_contains((string) $response->headers->get('Content-Type'), 'json') ? $response->json() : null,
            'errors' => $errors ?: null,
        ];
        $label();

        // The page's props on the dashboard the step was about, and every third step on the default one.
        app('session.store')->flush();
        $props = [];
        foreach ($number % 3 === 0 ? [$dashboard, null] : [$dashboard] as $asked) {
            $page = $client->flushHeaders()->actingAs($user->fresh())->withHeaders([
                'X-Inertia' => 'true', 'X-Inertia-Version' => (string) Inertia::getVersion(),
                'X-Inertia-Partial-Component' => 'dashboard',
                'X-Inertia-Partial-Data' => 'dashboards,defaultDashboardId,selectedDashboard,userWidgets,widgetDefinitions',
            ])->get('/dashboard'.($asked === null ? '' : "?dashboard={$asked}"));
            $props[] = $page->getStatusCode() === 200 ? $page->json('props') : ['status' => $page->getStatusCode(), 'location' => $page->headers->get('Location')];
        }
        $step['page'] = $props;
        $steps[] = $step;
    }

    $tables = [
        'dashboards' => DB::table('dashboards')->whereIn('user_id', $userIds)->orderBy('id')->get(['id', 'user_id', 'name', 'position']),
        'dashboard_widgets' => DB::table('dashboard_widgets')->whereIn('dashboard_id', DB::table('dashboards')->whereIn('user_id', $userIds)->select('id'))
            ->orderBy('id')->get(['id', 'dashboard_id', 'system_widget', 'widget_definition_id', 'position', 'width', 'height', 'config']),
        'users' => DB::table('users')->whereIn('id', $userIds)->orderBy('id')->get(['id', 'default_dashboard_id']),
    ];
    $scenario = ['user' => $user->id, 'plan' => $plan, 'sql' => $sql, 'steps' => $steps, 'tables' => $tables];
    $scenarios[] = json_decode(strtr(json_encode($scenario, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE), $labels), true);
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

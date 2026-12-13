<?php

/*
 * What PHP answers to random sequences of what the dashboard sends back about the user widgets it
 * draws, for `widget_writes_parity.rs`. Each scenario is an owner (on the paid plan, past the
 * paywall without it, not even that, or the shared demo account), the widgets they wrote with
 * state declarations of every type and some state already written, and a stranger with widgets of
 * their own. Then a random sequence of runtime error reports and state writes, valid or not
 * (wrong types, missing fields, stale revisions, undeclared keys, values that don't fit or weigh
 * too much, another user's widgets, unknown ids). Each step records the status and the JSON body;
 * at the end, the widgets' rows. It writes to a scratch database and rolls every scenario back.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/widget-writes-by-php.php \
 *         > rust/tests/fixtures/widget-writes-by-php.json
 */

use App\Models\User;
use App\Models\WidgetDefinition;
use App\Services\Widgets\InvalidWidget;
use App\Services\Widgets\WidgetDefinitionService;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Foundation\Http\Middleware\PreventRequestForgery;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();
// The shared accounts are only restricted off `local`.
$app->detectEnvironment(fn (): string => 'production');

config([
    'app.debug' => false, 'subscriptions.enabled' => true, 'session.driver' => 'array', 'cache.default' => 'array',
    'app.url' => 'http://localhost', 'app.demo.email' => 'demo@whisper.money',
]);

mt_srand(20261221);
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

$item = fn (string $type) => match ($type) {
    'string' => $pick(['', '  spaced  ', 'null', 'Ñandú ✓', '2026-08', 'a/b']),
    'number' => $pick([0, 7, -3, 1.5, 2.0, 1e3]),
    'boolean' => $pick([true, false]),
};
/** A value of the declaration's type, or one that doesn't fit it. */
$valueFor = function (?array $declaration) use ($pick, $maybe, $item): mixed {
    $junk = fn () => $pick([
        null, '', '   ', 'text', 5, 1.5, true, [], (object) [], ['a', ''], [1, 2], ['a' => 'b'], (object) ['0' => 'x', '1' => 'y'],
        ['k' => ['nested' => 1]], (object) ['' => 1], [str_repeat('k', 101) => 1], str_repeat('x', 16_384), str_repeat('é', 3_000),
    ]);
    if ($declaration === null || $maybe(25)) {
        return $junk();
    }
    $of = $declaration['of'] ?? 'string';

    return match ($declaration['type']) {
        'array' => array_map(fn () => $item($of), range(0, mt_rand(0, 4))),
        'record' => $maybe(15)
            ? array_map(fn () => $item($of), range(0, mt_rand(0, 2)))
            : (object) collect(range(0, mt_rand(0, 3)))->mapWithKeys(fn ($i) => [$pick(['2026-11', 'rent', '7', 'k'.$i]) => $item($of)])->all(),
        default => $item($declaration['type']),
    };
};
$declarations = function () use ($pick, $maybe, $item): array {
    $declarations = [];
    foreach (['note', 'count', 'shown', 'months', 'amounts', 'flags'] as $key) {
        if (! $maybe(60)) {
            continue;
        }
        $type = $pick(['string', 'number', 'boolean', 'array', 'record']);
        $declaration = ['type' => $type];
        if (in_array($type, ['array', 'record'], true)) {
            $declaration['of'] = $pick(['string', 'number', 'boolean']);
        }
        if ($maybe(40)) {
            $declaration['default'] = match ($type) {
                'array' => [$item($declaration['of'])],
                'record' => $maybe(50) ? (object) [] : ['a' => $item($declaration['of'])],
                default => $item($type),
            };
        }
        $declarations[$key] = $declaration;
    }

    return $declarations;
};

$scenarios = [];
for ($index = 0; $index < 60; $index++) {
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

    $widgets = [];
    foreach ([$user, $user, $user, $stranger] as $owner) {
        if (! $maybe(80)) {
            continue;
        }
        $widget = WidgetDefinition::factory()->for($owner)->declaringState($declarations())->create();
        if ($maybe(30)) {
            $widget->forceFill(['revision' => 2])->save();
        }
        if ($maybe(30)) {
            $widget->forceFill(['last_error' => ['revision' => 1, 'phase' => 'load', 'message' => 'old', 'stack' => null, 'component_stack' => null], 'last_error_at' => now()->subDay()])->save();
        }
        foreach ($widget->manifest['state'] ?? [] as $key => $declaration) {
            if ($maybe(30)) {
                try {
                    app(WidgetDefinitionService::class)->setState($widget, [$key => $valueFor($declaration)]);
                } catch (InvalidWidget) {
                }
            }
        }
        $widgets[] = $widget->fresh();
    }
    Carbon::setTestNow('2026-06-15 10:05:00');

    $userIds = [$user->id, $stranger->id];
    $definitionIds = WidgetDefinition::query()->whereIn('user_id', $userIds)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds),
        $insert('subscriptions', 'user_id', $userIds),
        $insert('widget_definitions', 'id', $definitionIds),
        $insert('widget_revisions', 'widget_definition_id', $definitionIds),
    ]));

    $own = array_values(array_filter($widgets, fn ($widget) => $widget->user_id === $user->id));
    $aWidget = fn (): ?WidgetDefinition => $own !== [] && $maybe(85) ? $pick($own) : ($widgets !== [] && $maybe(70) ? $pick($widgets) : null);
    $text = fn (int $max) => $maybe(80) ? $pick(['x is undefined', '  spaced  ', 'Ñandú ✓']) : $pick([str_repeat('m', $max), str_repeat('m', $max + 1), str_repeat('é', $max + 1)]);
    $junk = fn () => $pick([null, '', '   ', 7, 0, true, ['x'], 'abc']);

    $steps = [];
    foreach (range(1, mt_rand(8, 20)) as $number) {
        $widget = $aWidget();
        $id = $widget?->id ?? $pick([(string) Str::uuid(), 'not-a-uuid']);
        $payload = [];
        if ($maybe(35)) {
            [$method, $uri] = ['POST', "/widgets/{$id}/errors"];
            $revision = $widget?->revision ?? 1;
            $optional = fn (string $field, int $max) => $maybe(30) ? [] : [$field => $maybe(85) ? $text($max) : $pick([null, '', 5, ['x']])];
            $payload = [
                ...($maybe(95) ? ['revision' => $maybe(85) ? $pick([$revision, $revision, $revision - 1, $revision + 1]) : $pick([0, -1, '1', '01', ' 2 ', 1.0, 2.5, true, false, 'abc', null, '', [1]])] : []),
                ...($maybe(97) ? ['phase' => $maybe(92) ? $pick(['load', 'render']) : $pick(['boot', ' load ', 1, null, ''])] : []),
                ...($maybe(97) ? ['message' => $maybe(92) ? $text(2000) : $junk()] : []),
                ...$optional('stack', 8000),
                ...$optional('componentStack', 8000),
            ];
        } else {
            [$method, $uri] = ['PATCH', "/widgets/{$id}/state"];
            $declared = $widget?->manifest['state'] ?? [];
            $key = $declared !== [] && $maybe(85) ? $pick(array_keys($declared)) : $pick(['rent', ' note ', 'note', str_repeat('k', 65), 5, null, '', ['x']]);
            $payload = [
                ...($maybe(95) ? ['key' => $key] : []),
                ...($maybe(95) ? ['value' => $valueFor(is_string($key) ? ($declared[$key] ?? null) : null)] : []),
            ];
        }

        app('session.store')->flush();
        $client->flushHeaders()->actingAs($user->fresh());
        $response = $client->json($method, $uri, $payload, ['Accept' => 'application/json']);
        $steps[] = [
            'method' => $method, 'uri' => $uri, 'payload' => $payload,
            'status' => $response->getStatusCode(),
            'body' => str_contains((string) $response->headers->get('Content-Type'), 'json') ? json_decode($response->getContent()) : null,
        ];
    }

    $tables = [
        'widget_definitions' => DB::table('widget_definitions')->whereIn('user_id', $userIds)->orderBy('id')
            ->get(['id', 'state', 'last_error', 'last_error_at', 'revision', 'updated_at'])
            ->map(fn (object $row) => [...(array) $row, 'state' => json_decode((string) $row->state), 'last_error' => json_decode((string) $row->last_error)]),
    ];
    $scenarios[] = ['user' => $user->id, 'plan' => $plan, 'sql' => $sql, 'steps' => $steps, 'tables' => $tables];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR), "\n";

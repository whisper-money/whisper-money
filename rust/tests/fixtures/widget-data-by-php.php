<?php

/*
 * What PHP answers when the dashboard reads its user widgets' data, for `widget_data_parity.rs`.
 *
 * Each scenario has an owner (on the paid plan, past the paywall without it, unpaid, or the shared
 * demo account) and a stranger. Both have accounts with balances, categories, labels and labelled
 * transactions. The owner also has widgets whose manifests read the `/api/v1` endpoints the Rust
 * port serves, with random params:
 * - ids of their own rows, the stranger's, or none;
 * - filters, cursors, dashboard variables, `paginate: "all"` (now and then over more than one
 *   page) and lazy calls;
 * - now and then an endpoint it does not serve yet.
 *
 * Then come random reads: one widget's data, a dashboard's, and a lazy call with params, with or
 * without a range, valid or not. Each step records the status and the JSON body; the
 * `api_requests` rows are recorded at the end.
 *
 * It writes to an empty scratch database and rolls every scenario back. Regenerate from the
 * repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/widget-data-by-php.php \
 *         > rust/tests/fixtures/widget-data-by-php.json
 */

use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Budget;
use App\Models\Category;
use App\Models\Dashboard;
use App\Models\DashboardWidget;
use App\Models\Label;
use App\Models\SavingsGoal;
use App\Models\Transaction;
use App\Models\User;
use App\Models\WidgetDefinition;
use Illuminate\Contracts\Console\Kernel;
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

mt_srand(1873418151);
fake()->seed(1873418151);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};

/** Every row of every table but `migrations`, as INSERTs: the scratch database is empty but for a scenario's. */
$dump = function (): array {
    $pdo = DB::getPdo();
    $statements = [];
    foreach (DB::select('SHOW TABLES') as $table) {
        $name = array_values((array) $table)[0];
        if ($name === 'migrations') {
            continue;
        }
        $rows = DB::table($name)->get();
        if ($rows->isEmpty()) {
            continue;
        }
        $generated = array_column(DB::select(
            "SELECT COLUMN_NAME AS name FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND EXTRA LIKE '%GENERATED%'",
            [$name],
        ), 'name');
        $columns = array_values(array_diff(array_keys((array) $rows->first()), $generated));
        $tuples = $rows->map(fn (object $row): string => '('.implode(', ', array_map(
            fn (string $column): string => $row->{$column} === null ? 'NULL' : $pdo->quote((string) $row->{$column}),
            $columns,
        )).')');
        $statements[] = 'INSERT INTO `'.$name.'` (`'.implode('`, `', $columns).'`) VALUES '.$tuples->implode(', ');
    }

    return $statements;
};

$served = ['GET /savings-goals', 'GET /savings-goals/{savings_goal}', 'GET /budgets', 'GET /budgets/{budget}', 'GET /spaces', 'GET /accounts', 'GET /accounts/{account}', 'GET /accounts/{account}/balances', 'GET /transactions', 'GET /transactions/{transaction}', 'GET /categories', 'GET /categories/{category}', 'GET /labels', 'GET /labels/{label}'];
$listable = ['GET /savings-goals', 'GET /budgets', 'GET /accounts', 'GET /accounts/{account}/balances', 'GET /transactions', 'GET /categories', 'GET /labels'];
$notYet = ['GET /automation-rules', 'GET /achievements', 'GET /analytics/cashflow'];

/** Some of the user's (or the stranger's) rows, by what the path parameter names. */
$seed = function (User $user) use ($maybe): array {
    $space = $user->personalSpace;
    $accounts = Account::factory()->count(mt_rand(0, 3))->for($user)->create(['space_id' => $space?->id]);
    foreach ($accounts as $account) {
        foreach (range(1, mt_rand(0, 3)) as $offset) {
            AccountBalance::factory()->for($account)->create(['balance_date' => now()->subDays($offset * 7)->toDateString()]);
        }
    }
    $categories = Category::factory()->count(mt_rand(0, 3))->for($user)->create(['space_id' => $space?->id]);
    $labels = Label::factory()->count(mt_rand(0, 3))->for($user)->create(['space_id' => $space?->id]);
    $budgets = Budget::factory()->count(mt_rand(0, 2))->for($user)->monthly()->create();
    $goals = SavingsGoal::factory()->count(mt_rand(0, 2))->for($user)->create(['space_id' => $space?->id]);
    $transactions = collect();
    if ($accounts->isNotEmpty()) {
        // Now and then more than a page of the gateway's `paginate: "all"` reads (100 rows).
        foreach (range(1, $maybe(20) ? mt_rand(101, 140) : mt_rand(0, 12)) as $index) {
            $transaction = Transaction::factory()->for($user)->create([
                'account_id' => $accounts->random()->id,
                'category_id' => $categories->isNotEmpty() && $maybe(70) ? $categories->random()->id : null,
                'space_id' => $space?->id,
                'transaction_date' => now()->subDays(mt_rand(0, 90))->toDateString(),
                ...($maybe(25) ? ['source_description' => 'ACME '.mt_rand(1, 99)] : []),
            ]);
            if ($labels->isNotEmpty() && $maybe(40)) {
                $transaction->labels()->attach($labels->random()->id);
            }
            $transactions->push($transaction);
        }
    }

    return [
        'account' => $accounts->pluck('id')->all(),
        'transaction' => $transactions->pluck('id')->all(),
        'category' => $categories->pluck('id')->all(),
        'label' => $labels->pluck('id')->all(),
        'budget' => $budgets->pluck('id')->all(),
        'savings_goal' => $goals->pluck('id')->all(),
        'space' => [$space?->id],
    ];
};

/** One data call: an endpoint the port serves (or now and then one it does not yet), with params. */
$call = function (array $own, array $theirs) use ($pick, $maybe, $served, $listable, $notYet): array {
    $endpoint = $maybe(92) ? $pick($served) : $pick($notYet);
    $params = [];
    preg_match_all('/\{(\w+)\}/', $endpoint, $path);
    foreach ($path[1] as $name) {
        $ids = $maybe(80) ? $own[$name] : $theirs[$name];
        $params[$name] = $ids !== [] && $maybe(90) ? $pick($ids) : $pick([(string) Str::uuid(), 'not-a-uuid']);
    }
    $readAll = in_array($endpoint, $listable, true) && $maybe(25);
    if ($endpoint !== 'GET /spaces' && ! str_starts_with($endpoint, 'GET /budgets') && ! str_starts_with($endpoint, 'GET /achievements') && $maybe(20)) {
        $params['space'] = $maybe(80) ? $own['space'][0] : $pick([$theirs['space'][0], (string) Str::uuid()]);
    }
    if (in_array($endpoint, $listable, true) && ! $readAll && $maybe(30)) {
        $params['limit'] = $pick([1, 2, 5, 100, '3']);
    }
    if ($endpoint === 'GET /transactions') {
        if ($maybe(40)) {
            $params['from'] = $pick(['{{range.from}}', '2026-05-01', '{{ range.from }}']);
        }
        if ($maybe(40)) {
            $params['to'] = $pick(['{{range.to}}', '2026-06-30']);
        }
        if ($maybe(20) && $own['label'] !== []) {
            $params['label_ids'] = [$pick($own['label'])];
        }
        if ($maybe(15) && $own['category'] !== []) {
            $params['category_id'] = $pick($own['category']);
        }
        if ($maybe(10)) {
            $params['min_amount'] = $pick([-5000, 0, 100]);
        }
    }
    if ($endpoint === 'GET /analytics/cashflow') {
        $params = ['from' => '{{range.from}}', 'to' => '{{range.to}}'];
    }

    return [
        'endpoint' => $endpoint,
        ...($params !== [] ? ['params' => $params] : []),
        ...($readAll ? ['paginate' => 'all'] : []),
        ...($maybe(35) ? ['lazy' => true] : []),
    ];
};

/** A range the dashboard may send, valid or not. */
$range = fn () => $maybe(50) ? null : ($maybe(60) ? $pick([
    ['from' => '2026-06-01', 'to' => '2026-06-30'],
    ['from' => '2026-05-01', 'to' => '2026-05-31'],
    ['from' => '2026-01-01', 'to' => '2026-12-31'],
]) : $pick([
    ['from' => '2016-02-29', 'to' => '2026-03-01'],
    ['from' => '2016-02-29', 'to' => '2026-03-02'],
    ['from' => '2026-06-30', 'to' => '2026-06-01'],
    ['from' => '2026-6-1', 'to' => '2026-06-30'],
    ['from' => '2026-02-30', 'to' => '2026-03-01'],
    ['from' => '2026-06-01'],
    ['to' => '2026-06-30'],
    ['from' => '', 'to' => ''],
    'x',
    '',
]));

$scenarios = [];
for ($index = 0; $index < 60; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-06-15 10:00:00');
    // Each scenario rolls back, so the unique names it used are free again.
    fake()->unique(true);

    $plan = $pick(['pro', 'pro', 'pro', 'pro', 'pro', 'free', 'unpaid', 'demo']);
    $factory = User::factory()->onboarded();
    $factory = match ($plan) {
        'pro', 'demo' => $factory->subscribed(),
        'free' => $factory->paywallSeen(),
        'unpaid' => $factory,
    };
    $user = $factory->create([
        'currency_code' => 'EUR', 'timezone' => $pick(['UTC', 'America/New_York', 'Pacific/Auckland']), 'locale' => 'en',
        ...($plan === 'demo' ? ['email' => 'demo@whisper.money'] : []),
    ]);
    $stranger = User::factory()->onboarded()->subscribed()->create();
    $own = $seed($user);
    $theirs = $seed($stranger);
    $dashboard = Dashboard::factory()->for($user)->create();
    $strangersDashboard = Dashboard::factory()->for($stranger)->create();

    $widgets = [];
    foreach (range(1, mt_rand(1, 3)) as $number) {
        $data = [];
        foreach (range(1, mt_rand(1, 4)) as $key) {
            $data["call{$key}"] = $call($own, $theirs);
        }
        // More than a page of transactions: read them all, past the gateway's 100-row pages.
        if (count($own['transaction']) > 100 && $maybe(70)) {
            $data['all'] = ['endpoint' => 'GET /transactions', 'paginate' => 'all', ...($maybe(50) ? ['params' => ['from' => '{{range.from}}']] : [])];
        }
        $widget = WidgetDefinition::factory()->for($user)->create([
            'manifest' => ['name' => "Widget {$number}", 'size' => ['width' => '1/2', 'height' => 'm'], 'data' => $data],
        ]);
        if ($maybe(80)) {
            DashboardWidget::factory()->for($dashboard)->create(['system_widget' => null, 'widget_definition_id' => $widget->id, 'width' => '1/2', 'height' => 'm']);
        }
        $widgets[] = $widget;
    }
    $strangersWidget = WidgetDefinition::factory()->for($stranger)->create();
    DashboardWidget::factory()->for($strangersDashboard)->create(['system_widget' => null, 'widget_definition_id' => $strangersWidget->id, 'width' => '1/2', 'height' => 'm']);

    $sql = $dump();
    Carbon::setTestNow('2026-06-15 10:05:00');

    $steps = [];
    foreach (range(1, mt_rand(3, 7)) as $number) {
        $kind = $pick(['widget', 'widget', 'dashboard', 'lazy', 'lazy']);
        $query = [];
        $chosenRange = $range();
        if ($chosenRange !== null) {
            $query['range'] = $chosenRange;
        }
        if ($kind === 'dashboard') {
            $id = $maybe(85) ? $dashboard->id : $pick([$strangersDashboard->id, (string) Str::uuid()]);
            $uri = "/dashboards/{$id}/widgets/data";
        } else {
            $widget = $maybe(88) ? $pick($widgets) : $strangersWidget;
            $id = $maybe(95) ? $widget->id : (string) Str::uuid();
            $uri = "/widgets/{$id}/data";
            if ($kind === 'lazy') {
                $calls = $widget->manifest['data'] ?? [];
                $lazyKeys = array_keys(array_filter($calls, fn ($call) => ($call['lazy'] ?? false) === true));
                $key = $lazyKeys !== [] && $maybe(80) ? $pick($lazyKeys) : ($maybe(70) && $calls !== [] ? $pick(array_keys($calls)) : 'nothing');
                $uri .= "/{$key}";
                if ($maybe(60)) {
                    $query['params'] = $maybe(60) ? $pick(['{}', '{"limit": 1}', '{"limit": "2"}', '{"from": "{{range.from}}"}']) : $pick([
                        '{}', '[]', '{"limit": 1}', '{"limit": "2"}', '{"space": null}', '{"nothing": 1}', '{"from": "{{range.from}}"}',
                        '{"0": 1}', '[1]', 'null', 'not json', '', '{"label_ids": ["x"]}', '{"limit": 500}', '{"starting_after": "x"}',
                    ]);
                }
            }
        }

        $client->flushHeaders()->actingAs($user->fresh());
        $url = $uri.($query === [] ? '' : '?'.http_build_query($query));
        $response = $client->withHeaders(['Accept' => 'application/json'])->get($url);
        $steps[] = [
            'url' => $url,
            'status' => $response->getStatusCode(),
            'location' => $response->headers->get('Location') === null ? null : preg_replace('#^https?://[^/]+#', '', $response->headers->get('Location')),
            'body' => json_decode($response->getContent()),
        ];
    }

    $apiRequests = DB::table('api_requests')->orderBy('endpoint')->orderBy('status')
        ->get(['user_id', 'method', 'endpoint', 'credential', 'status'])->all();
    $scenarios[] = ['user' => $user->id, 'plan' => $plan, 'sql' => $sql, 'steps' => $steps, 'api_requests' => $apiRequests];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR), "\n";

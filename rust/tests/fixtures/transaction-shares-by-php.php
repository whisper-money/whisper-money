<?php

/*
 * What a transaction's own share does to every figure, for `transaction_shares_parity.rs`: the users
 * of `forecast-scenarios.php`, their transactions given random shares (two decimals, none, all, or
 * inherited), labels and budget snapshots, who then set, reset and spoil shares one by one and in
 * bulk, split rows, and read the figures between writes.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/transaction-shares-by-php.php \
 *         > rust/tests/fixtures/transaction-shares-by-php.json
 */

use App\Models\Account;
use App\Models\ExchangeRate;
use App\Models\Label;
use App\Models\Transaction;
use App\Services\BudgetTransactionService;
use App\Services\ExchangeRateService;
use App\Services\Forecast\ForecastCalendar;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261224);
config(['app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array', 'subscriptions.enabled' => false]);

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};

/** A share as a row holds it, mostly one of its own. */
$aShare = fn (): int|float|null => $maybe(30) ? null : $pick([0, 100, 50, 25, 12.5, 35.71, 33.33, 0.01, 99.99, mt_rand(0, 10_000) / 100]);
/** A share as a request sends it, at times one the rules refuse. */
$sentShare = fn (): mixed => $maybe(60) ? $aShare() : $pick([
    100.01, -1, -0.01, 35.714, 'half', '35.71', ' 40 ', '+5', '.5', '5.', '1e1', 1e1, '', true, false, [], [1, 2], ['a' => 1], '100.00', '0', '12.345', 'abc'.str_repeat('x', 120), 101,
]);

$worlds = [];
for ($index = 0; $index < 12; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts] = $seedScenario();
    $start = $pick($starts);
    foreach (range(-9, 1) as $month) {
        foreach (['eur', 'usd', 'jpy'] as $base) {
            $rates = [];
            foreach (array_diff(['eur', 'usd', 'jpy'], [$base]) as $currency) {
                $rates[$currency] = round(mt_rand(50, 1500) / 100, 2);
            }
            ExchangeRate::query()->create(['base_currency' => $base, 'date' => ForecastCalendar::monthStart($start, $month), 'rates' => $rates]);
        }
    }

    // The scenarios share accounts at 50 % only, seldom: odd shares catch the rounding.
    foreach (Account::withTrashed()->where('user_id', $user->id)->pluck('id') as $accountId) {
        DB::table('accounts')->where('id', $accountId)->update(['ownership_percentage' => $pick([100, 100, 50, 33, 1])]);
    }
    $labelIds = Label::factory()->count(3)->sequence(fn ($sequence): array => ['name' => 'Label '.$sequence->index])->create(['user_id' => $user->id, 'space_id' => $spaceId])->pluck('id')->all();
    foreach (DB::table('transactions')->where('user_id', $user->id)->orderBy('id')->pluck('id') as $id) {
        // Odd amounts, for the same reason.
        DB::table('transactions')->where('id', $id)->update(['ownership_percentage' => $aShare(), 'amount' => DB::raw('amount + '.mt_rand(-49, 49))]);
        if ($maybe(30)) {
            DB::table('label_transaction')->insert(['id' => (string) Str::uuid7(), 'label_id' => $pick($labelIds), 'transaction_id' => $id]);
        }
    }

    Carbon::setTestNow($start.' 12:00:00');
    foreach (Transaction::query()->where('user_id', $user->id)->orderBy('id')->get() as $transaction) {
        app(BudgetTransactionService::class)->assignTransaction($transaction);
    }
    $periodIds = DB::table('budget_periods')->whereIn('budget_id', DB::table('budgets')->where('user_id', $user->id)->select('id'))->pluck('id')->all();
    foreach ($periodIds as $periodId) {
        DB::table('budget_periods')->where('id', $periodId)->update(['close_to_limit_notified' => $maybe(60), 'over_limit_notified' => $maybe(60)]);
    }
    $token = $user->createToken('t', ['api:read'])->plainTextToken;

    $owned = fn (string $table): array => DB::table($table)->where('user_id', $user->id)->pluck('id')->all();
    [$accountIds, $transactionIds, $budgetIds, $spaceIds] = [$owned('accounts'), $owned('transactions'), $owned('budgets'), DB::table('spaces')->where('owner_id', $user->id)->pluck('id')->all()];
    $sql = array_values(array_filter([
        $insert('users', 'id', [$user->id]), $insert('spaces', 'id', $spaceIds), $insert('space_user', 'space_id', $spaceIds),
        $insert('personal_access_tokens', 'tokenable_id', [$user->id]), $insert('exchange_rates', 'base_currency', ['eur', 'usd', 'jpy']),
        $insert('banks', 'id', DB::table('accounts')->whereIn('id', $accountIds)->pluck('bank_id')->filter()->unique()->values()->all()),
        $insert('accounts', 'id', $accountIds), $insert('account_balances', 'account_id', $accountIds),
        $insert('categories', 'user_id', [$user->id]), $insert('labels', 'user_id', [$user->id]),
        $insert('transactions', 'id', $transactionIds), $insert('label_transaction', 'transaction_id', $transactionIds),
        $insert('budgets', 'id', $budgetIds), $insert('budget_category', 'budget_id', $budgetIds), $insert('budget_label', 'budget_id', $budgetIds),
        $insert('budget_periods', 'budget_id', $budgetIds), $insert('budget_transactions', 'budget_period_id', $periodIds),
    ]));

    /** Every live row's share and every snapshot, whichever ids the parts of a split got. */
    $state = fn (): array => [
        'shares' => DB::table('transactions')->where('user_id', $user->id)->whereNull('deleted_at')
            ->selectRaw("concat_ws('|', coalesce(split_parent_id, id), amount, coalesce(ownership_percentage, '-')) as line")->orderBy('line')->pluck('line')->all(),
        'budgets' => DB::table('budget_transactions')->whereIn('budget_period_id', $periodIds)
            ->selectRaw("concat_ws('|', budget_period_id, transaction_id, amount) as line")->orderBy('line')->pluck('line')->all(),
        'alerts' => DB::table('budget_periods')->whereIn('id', $periodIds)
            ->selectRaw("concat_ws('|', id, close_to_limit_notified, over_limit_notified) as line")->orderBy('line')->pluck('line')->all(),
    ];

    $steps = [];
    for ($number = 0; $number < 25; $number++) {
        $live = Transaction::query()->where('user_id', $user->id)->orderBy('id')->get(['id', 'amount', 'split_parent_id']);
        $row = $live->random(1)->first();
        $first = ForecastCalendar::monthStart($start, -mt_rand(0, 4));
        $range = [$first, ForecastCalendar::horizonEnd($first, mt_rand(1, 3))];
        $period = ['from' => $range[0], 'to' => $range[1]];
        $filters = ['date_from' => $range[0], 'date_to' => $range[1], ...($maybe(30) ? ['label_ids' => [$pick($labelIds)]] : []), ...($maybe(20) ? ['account_ids' => [$pick($accountIds)]] : []), ...($maybe(20) ? ['amount_max' => 0] : [])];

        $roll = mt_rand(1, 100);
        [$method, $path, $payload] = match (true) {
            $roll <= 20 => ['PATCH', '/transactions/'.$row->id, ['ownership_percentage' => $sentShare(), ...($maybe(15) ? ['notes' => 'Shared'] : [])]],
            $roll <= 38 => ['PATCH', '/transactions/bulk', [
                ...($maybe(80) ? ['transaction_ids' => $live->random(min(8, $live->count()))->pluck('id')->all()] : ['filters' => $filters]),
                'ownership_percentage' => $sentShare(), ...($maybe(15) ? ['notes' => null] : []),
            ]],
            $roll <= 43 && $row->split_parent_id === null && abs($row->amount) > 3 => ['POST', '/transactions/'.$row->id.'/split', ['splits' => [['amount' => $row->amount - ($part = intdiv($row->amount, 3))], ['amount' => $part]]]],
            default => ['GET', ...$pick([
                ['/api/cashflow/summary', $period], ['/api/cashflow/sankey', $period], ['/api/cashflow/trend', []], ['/api/cashflow/breakdown', [...$period, 'type' => $pick(['expense', 'income'])]],
                ['/api/cashflow/monthly-savings', ['month' => substr($range[0], 0, 7)]], ['/api/dashboard/monthly-spending', $period], ['/api/dashboard/top-categories', $period], ['/api/dashboard/net-worth', $period],
                ['/api/transactions/analysis', $filters], ['/api/transactions/summary', $filters], ['/api/transactions/'.$row->id, []],
                ['/api/v1/analytics/spending-by-label', $period], ['/api/v1/analytics/spending-by-category', $period],
                ['/api/v1/analytics/aggregate', [...$period, 'metrics' => ['sum', 'count', 'avg', 'min', 'max'], 'group_by' => [$pick(['month', 'category', 'type'])]]],
                ['/transactions', $filters], ['/transactions', $filters],
            ])],
        };

        Cache::flush();
        app()->forgetInstance(ExchangeRateService::class);
        app('auth')->forgetGuards();
        $client->flushHeaders();
        $api = str_starts_with($path, '/api/v1');
        $page = $path === '/transactions';
        if ($api) {
            $client->withHeader('Authorization', 'Bearer '.$token);
        } else {
            $client->actingAs($user->fresh());
        }
        if ($page) {
            $client->withHeaders(['X-Inertia' => 'true', 'X-Inertia-Version' => (string) Inertia\Inertia::getVersion(), 'X-Inertia-Partial-Component' => 'transactions/index', 'X-Inertia-Partial-Data' => 'transactions,dayTotals,filterSummary']);
        }
        $uri = $method === 'GET' && $payload !== [] ? $path.'?'.http_build_query($payload) : $path;
        $response = $page ? $client->get($uri) : $client->json($method, $uri, $method === 'GET' ? [] : $payload);
        $body = $response->json();

        $steps[] = [
            'method' => $method, 'uri' => $uri, 'body' => $method === 'GET' ? null : json_encode($payload, JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR),
            'status' => $response->getStatusCode(),
            'answer' => $page ? array_intersect_key($body['props'], ['dayTotals' => 1, 'filterSummary' => 1]) + ['shares' => array_map(fn (array $row): array => [$row['id'], $row['ownership_percentage'], $row['effective_ownership_percentage']], $body['props']['transactions']['data'])] : $body,
            'state' => $method === 'GET' ? null : $state(),
        ];
    }

    $worlds[] = ['user' => $user->id, 'token' => $token, 'at' => $start.'T12:00:00Z', 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

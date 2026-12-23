<?php

/*
 * What the read tools of the MCP server that work out a figure answer, for
 * `mcp_read_tools_parity.rs`: the users of `forecast-scenarios.php`, with labels, savings goals,
 * credit cards, exchange rates and a space shared with another member, whose assistant calls each
 * tool with random arguments, some of them spoiled. `mcp-by-php.php` covers the protocol around
 * them.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/mcp-read-tools-by-php.php \
 *         > rust/tests/fixtures/mcp-read-tools-by-php.json
 */

use App\Enums\AccountType;
use App\Enums\CategoryType;
use App\Enums\ForecastFrequency;
use App\Features\Forecast;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Budget;
use App\Models\BudgetPeriod;
use App\Models\BudgetTransaction;
use App\Models\Category;
use App\Models\CreditCardDetail;
use App\Models\ExchangeRate;
use App\Models\ForecastItem;
use App\Models\Label;
use App\Models\SavingsGoal;
use App\Models\Space;
use App\Models\Transaction;
use App\Models\User;
use App\Services\ExchangeRateService;
use App\Services\Forecast\ForecastCalendar;
use App\Services\SavingsGoals\SavingsGoalPeriodService;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;
use Laravel\Pennant\Feature;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261223);
config(['app.debug' => false, 'cache.default' => 'array', 'subscriptions.enabled' => true]);

/** Labels on the user's movements, savings goals and rows of the user's own in `$spaceId`. */
$enrich = function (User $user, string $spaceId, string $start) use ($pick, $maybe, $day): void {
    $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
    $transactionIds = DB::table('transactions')->where($owned)->orderBy('id')->pluck('id')->all();
    $labelIds = [];
    foreach (range(1, mt_rand(2, 4)) as $index) {
        $labelIds[] = Label::factory()->create([
            ...$owned, 'name' => $pick(['Viaje', 'ñu', 'Casa/2', 'Trip ☕']).' '.mt_rand(), 'archived_at' => $maybe(20) ? now() : null, 'deleted_at' => $maybe(10) ? now() : null,
        ])->id;
    }
    $goals = [];
    foreach (range(1, mt_rand(1, 5)) as $index) {
        Carbon::setTestNow($day(ForecastCalendar::monthStart($start, -3), 45).' 08:00:00');
        $goal = SavingsGoal::factory();
        $goal = match ($pick(['amount', 'income', 'one-off', 'one-off'])) {
            'amount' => $goal->monthly($pick([0, mt_rand(5, 600) * 100])),
            'income' => $goal->incomeRate((float) $pick([5, 12.5, 20, 33.3])),
            default => $goal->state([
                'initial_amount' => $pick([0, mt_rand(100, 90_000)]),
                'target_amount' => mt_rand(1000, 900_000),
                'target_date' => $maybe(60) ? $day($start, 200) : null,
            ]),
        };
        $goal = $goal->create([
            ...$owned, 'name' => 'Goal '.mt_rand(), 'position' => $pick([null, 0, 1, 2]), 'notify_on_month_end_reminder' => $maybe(50), 'deleted_at' => $maybe(8) ? now() : null,
        ]);
        if ($goal->isMonthly() && $maybe(80)) {
            app(SavingsGoalPeriodService::class)->advance($goal->load('user'));
        }
        if ($maybe(20)) {
            $goal->forceFill(['archived_at' => $day($start, 30).' 10:00:00', 'archived_saved_amount' => mt_rand(0, 90_000)])->save();
        }
        $labelIds[] = $goal->label_id;
    }
    foreach ($transactionIds as $id) {
        if ($maybe(35)) {
            foreach (array_unique([$pick($labelIds), $pick($labelIds)]) as $labelId) {
                DB::table('label_transaction')->insert(['id' => (string) Str::uuid7(), 'label_id' => $labelId, 'transaction_id' => $id]);
            }
        }
        if ($maybe(20)) {
            DB::table('transactions')->where('id', $id)->update([
                'creditor_name' => $pick(['Café Ñ/1', 'ACME "Ltd"', null]), 'debtor_name' => $pick(['Me', null]), 'notes' => $pick(["line\ntwo", '', null]),
                'category_source' => $pick(['manual', 'rule', 'ai', null]), 'split_parent_id' => $maybe(10) ? $pick($transactionIds) : null,
            ]);
        }
    }
};

/** What another member and the user keep in a space they share. */
$fill = function (User $user, Space $space, string $start) use ($pick, $maybe, $day): void {
    $owned = ['user_id' => $user->id, 'space_id' => $space->id];
    $category = Category::factory()->create([...$owned, 'type' => CategoryType::Expense, 'name' => 'Shared '.mt_rand()]);
    foreach (range(1, 2) as $index) {
        $account = Account::factory()->create([...$owned, 'name' => 'Joint '.$index, 'type' => $pick([AccountType::Checking, AccountType::CreditCard]), 'currency_code' => $user->currency_code, 'position' => $index]);
        foreach (range(1, mt_rand(2, 8)) as $_) {
            Transaction::factory()->create([
                ...$owned, 'account_id' => $account->id, 'category_id' => $maybe(70) ? $category->id : null, 'currency_code' => $account->currency_code,
                'amount' => mt_rand(-90_000, 9000), 'transaction_date' => $day($start, 60),
            ]);
        }
    }
    $budget = Budget::factory()->forCategories($category)->create([...$owned, 'name' => 'Joint '.mt_rand()]);
    BudgetPeriod::factory()->create(['budget_id' => $budget->id, 'start_date' => ForecastCalendar::monthStart($start), 'end_date' => ForecastCalendar::horizonEnd(ForecastCalendar::monthStart($start), 1), 'allocated_amount' => 50_000]);
};

$ask = function (string $token, string $tool, array $arguments): array {
    Cache::flush();
    app('auth')->forgetGuards();
    app()->forgetInstance(ExchangeRateService::class);
    Feature::flushCache();
    $body = json_encode(['jsonrpc' => '2.0', 'id' => 1, 'method' => 'tools/call', 'params' => ['name' => $tool, 'arguments' => $arguments === [] ? new stdClass : $arguments]], JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR);
    $response = app(Kernel::class)->handle(Request::create('/mcp', 'POST', [], [], [], [
        'CONTENT_TYPE' => 'application/json', 'HTTP_ACCEPT' => 'application/json, text/event-stream', 'HTTP_AUTHORIZATION' => 'Bearer '.$token,
    ], $body));
    $answer = json_decode((string) $response->getContent(), true, flags: JSON_THROW_ON_ERROR);

    return [
        'tool' => $tool, 'body' => $body,
        'text' => $answer['result']['content'][0]['text'] ?? $answer['error']['message'],
        'failed' => $answer['result']['isError'] ?? null,
    ];
};

$worlds = [];
for ($index = 0; $index < 17; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $personalId, 'starts' => $starts] = $seedScenario();
    $start = $pick($starts);
    $user->subscriptions()->create(['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_status' => 'active', 'stripe_price' => 'price_factory']);
    if ($index % 4 !== 3) {
        Feature::for($user)->activate(Forecast::class);
    }
    for ($month = -9; $month <= 1; $month++) {
        foreach (['eur', 'usd', 'jpy'] as $base) {
            $rates = [];
            foreach (['eur', 'usd', 'jpy'] as $currency) {
                if ($currency !== $base) {
                    $rates[$currency] = round(mt_rand(50, 1500) / 100, 2);
                }
            }
            ExchangeRate::query()->create(['base_currency' => $base, 'date' => ForecastCalendar::monthStart($start, $month), 'rates' => $rates]);
        }
    }

    $other = User::factory()->create(['currency_code' => 'EUR']);
    $shared = Space::factory()->create(['owner_id' => $other->id, 'personal' => false]);
    $shared->members()->attach($user->id, ['id' => (string) Str::uuid(), 'role' => 'member']);
    foreach ([$user, $other] as $member) {
        $fill($member, $shared, $start);
        $enrich($member, $shared->id, $start);
    }
    $enrich($user, $personalId, $start);
    // A yearly charge no salary covers, and at times the savings that would: what an alert names and suggests.
    $owned = ['user_id' => $user->id, 'space_id' => $personalId];
    if ($maybe(60)) {
        $checking = Account::query()->where($owned)->notArchived()->where('type', AccountType::Checking)->first();
        if ($checking !== null) {
            ForecastItem::factory()->amount(-mt_rand(5, 90) * 100_000)->create([...$owned, 'account_id' => $checking->id, 'name' => 'Seguro/ñ '.$index, 'frequency' => ForecastFrequency::Yearly, 'anchor_date' => ForecastCalendar::addDays($start, mt_rand(20, 200))]);
        }
        $reserve = Account::factory()->create([...$owned, 'name' => 'Reserve', 'type' => AccountType::Savings, 'currency_code' => $user->currency_code, 'position' => 9]);
        AccountBalance::factory()->create(['account_id' => $reserve->id, 'balance_date' => ForecastCalendar::addDays($start, -3), 'balance' => 90_000_000]);
    }

    $userIds = [$user->id, $other->id];
    $accountIds = Account::withTrashed()->whereIn('user_id', $userIds)->pluck('id')->all();
    foreach (Account::query()->whereIn('user_id', $userIds)->where('type', AccountType::CreditCard)->get() as $card) {
        if ($maybe(80)) {
            $closing = $day($start, 20);
            CreditCardDetail::factory()->create([
                'account_id' => $card->id, 'credit_limit' => $maybe(70) ? mt_rand(1000, 900_000) : null,
                'statement_closing_date' => $maybe(75) ? $closing : null, 'payment_due_date' => $maybe(75) ? ForecastCalendar::addDays($closing, mt_rand(2, 20)) : null,
                'statement_frequency' => $pick(['monthly', 'monthly', 'weekly']),
            ]);
        }
    }
    $budgetIds = Budget::withTrashed()->whereIn('user_id', $userIds)->pluck('id')->all();
    foreach ($budgetIds as $budgetId) {
        DB::table('budgets')->where('id', $budgetId)->update(['expense_type' => $pick(['fixed', 'variable'])]);
        foreach (DB::table('budget_periods')->where('budget_id', $budgetId)->pluck('id') as $periodId) {
            DB::table('budget_periods')->where('id', $periodId)->update(['carried_over_amount' => $pick([0, mt_rand(-9000, 90_000)])]);
            foreach (Transaction::query()->where('user_id', $user->id)->inRandomOrder(mt_rand())->limit(mt_rand(0, 4))->get() as $spent) {
                if (! DB::table('budget_transactions')->where(['budget_period_id' => $periodId, 'transaction_id' => $spent->id])->exists()) {
                    BudgetTransaction::factory()->create(['budget_period_id' => $periodId, 'transaction_id' => $spent->id, 'amount' => -$spent->amount]);
                }
            }
        }
    }

    $now = CarbonImmutable::parse($start.' '.mt_rand(0, 23).':'.mt_rand(10, 59).':00', $user->timezone)->utc();
    Carbon::setTestNow($now);
    $token = $user->createToken('t', ['mcp:read'])->plainTextToken;

    $transactionIds = Transaction::withTrashed()->whereIn('user_id', $userIds)->pluck('id')->all();
    // Rows the user renamed carry the text they arrived with; the backfill hasn't reached a few.
    foreach ($transactionIds as $transactionId) {
        if ($maybe(35)) {
            DB::table('transactions')->where('id', $transactionId)->update(['source_description' => $pick([null, 'ACME '.mt_rand(1, 99), 'Movement ñ/1', 'a_b 100%'])]);
        }
    }
    $goalIds = SavingsGoal::withTrashed()->whereIn('user_id', $userIds)->pluck('id')->all();
    $itemIds = DB::table('forecast_items')->whereIn('user_id', $userIds)->pluck('id')->all();
    $spaceIds = Space::query()->whereIn('owner_id', $userIds)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds), $insert('spaces', 'id', $spaceIds), $insert('space_user', 'space_id', $spaceIds),
        $insert('personal_access_tokens', 'tokenable_id', $userIds), $insert('subscriptions', 'user_id', $userIds),
        $insert('features', 'scope', array_map(fn (string $id): string => User::class.'|'.$id, $userIds)),
        $insert('exchange_rates', 'base_currency', ['eur', 'usd', 'jpy']),
        $insert('banks', 'id', Account::withTrashed()->whereIn('id', $accountIds)->pluck('bank_id')->filter()->unique()->values()->all()),
        $insert('accounts', 'id', $accountIds), $insert('account_balances', 'account_id', $accountIds), $insert('credit_card_details', 'account_id', $accountIds),
        $insert('categories', 'user_id', $userIds), $insert('labels', 'user_id', $userIds),
        $insert('transactions', 'id', $transactionIds), $insert('label_transaction', 'transaction_id', $transactionIds),
        $insert('budgets', 'id', $budgetIds), $insert('budget_category', 'budget_id', $budgetIds), $insert('budget_label', 'budget_id', $budgetIds),
        $insert('budget_periods', 'budget_id', $budgetIds),
        $insert('budget_transactions', 'budget_period_id', DB::table('budget_periods')->whereIn('budget_id', $budgetIds)->pluck('id')->all()),
        $insert('savings_goals', 'id', $goalIds), $insert('savings_goal_periods', 'savings_goal_id', $goalIds),
        $insert('forecast_account_settings', 'account_id', $accountIds), $insert('forecast_items', 'id', $itemIds),
        $insert('forecast_item_versions', 'forecast_item_id', $itemIds), $insert('forecast_item_overrides', 'forecast_item_id', $itemIds),
        $insert('forecast_matches', 'forecast_item_id', $itemIds), $insert('forecast_excluded_transactions', 'transaction_id', $transactionIds),
        $insert('forecast_estimate_adjustments', 'user_id', $userIds),
    ]));

    $foreignIds = fn (string $table): string => (string) DB::table($table)->where('user_id', $other->id)->value('id');
    $ids = [];
    foreach (['accounts', 'categories', 'labels'] as $table) {
        $ids[$table] = DB::table($table)->where(['user_id' => $user->id, 'space_id' => $personalId])->orderBy('id')->pluck('id')->all();
    }
    // An id of the user's in the personal space, mostly; else of another member, or none.
    $id = fn (string $table): mixed => $maybe(94) ? $pick($ids[$table]) : $pick([$foreignIds($table), (string) Str::uuid(), 'nope', '', '0', 5]);
    $someIds = fn (string $table): mixed => $maybe(94) ? array_map(fn () => $id($table), range(1, mt_rand(1, 3))) : $pick([[], $id($table), null, ['k' => $id($table)], [[$id($table)]], implode(',', [$id($table), $id($table)])]);
    $space = fn (): array => $maybe(75) ? [] : ['space' => $pick([$personalId, $shared->id, $shared->id, $other->activeSpace()->id, 'nope', ''])];
    $range = function (bool $timed, bool $strict = false) use ($pick, $maybe, $day, $start): array {
        $from = ForecastCalendar::monthStart($start, -mt_rand(0, 4));
        $from = $maybe(60) ? $from : $day($from, 14);
        $to = $maybe(50) ? ForecastCalendar::horizonEnd($from, mt_rand(1, 3)) : ForecastCalendar::addDays($from, mt_rand(0, 100));
        $spoiled = ['', ' ', null, 'nope', 5, 20270101, 1.5, true, ['a'], '2026-02-30', $strict ? '2027/3/4' : $pick(['2027/3/4', '4 March 2027', '2027-3-4', 'yesterday', '03/04/2027', ' 2027-03-04 '])];
        if ($timed) {
            $spoiled = [...$spoiled, $from.' 18:30:00', $from.'T23:30:00-05:00', $from.'T10:00:00Z'];
        }
        if ($timed || $strict) {
            // Whole centuries of net worth would fill the fixture.
            $spoiled = [...$spoiled, '0000-00-00', '1000-01-01', '9999-12-31', '10000-01-01', '0999-12-31'];
        }
        $range = ['from' => $from, 'to' => $to];
        if ($maybe(14)) {
            $range[$pick(['from', 'to'])] = $pick($spoiled);
        }
        if ($maybe(4)) {
            $range = ['from' => $range['to'], 'to' => $range['from']];
        }
        if ($maybe(4)) {
            unset($range[$pick(['from', 'to'])]);
        }

        return $range;
    };
    $busyDay = substr((string) DB::table('transactions')->where(['user_id' => $user->id, 'space_id' => $personalId])->whereNull('deleted_at')
        ->whereBetween('transaction_date', [ForecastCalendar::monthStart($start, -2), $start])->orderBy('id')->value('transaction_date'), 0, 10);
    // Bounds that carry a time of day, or a timezone, half of the times.
    $anyHour = function () use ($range, $pick, $maybe, $busyDay): array {
        $asked = [...$range(false), ...($maybe(25) ? ['from' => $busyDay] : [])];
        foreach ($maybe(50) ? ['from', 'to'] : [] as $bound) {
            if ($maybe(65) && preg_match('/^\d{4}-\d\d-\d\d$/', (string) (is_string($asked[$bound] ?? null) ? $asked[$bound] : '')) === 1) {
                $asked[$bound] .= $pick([' 00:00:00', ' 00:00:00.5', ' 00:00:01', ' 09:15:00', 'T18:30:00Z', 'T23:59:59', 'T23:30:00-05:00', 'T01:00:00+02:00']);
            }
        }

        return $asked;
    };
    $sometimes = fn (int $percent, string $key, Closure $value): array => $maybe($percent) ? [$key => $value()] : [];
    $texts = ['Movement', 'ñ/1', 'acme', '100%', 'a_b', '', null, 5, 1.5, 2.0, true, ['x']];
    $list = fn (array $values): mixed => $maybe(90) ? ($maybe(94) ? array_slice(collect($values)->shuffle(mt_rand())->all(), 0, mt_rand(1, 2)) : [$values[0], $values[0]]) : $pick([[], null, $pick($values), implode(',', [$pick($values), $pick($values)]), ['k' => $pick($values)], ['nope'], [5]]);

    // At most 60 in all, what a user may ask in a minute.
    $calls = [
        'search_transactions' => [10, fn (): array => [
            ...$space(), ...$sometimes(45, 'query', fn () => $pick($texts)), ...$sometimes(25, 'account_id', fn () => $id('accounts')), ...$sometimes(25, 'category_id', fn () => $id('categories')),
            ...$sometimes(25, 'label_ids', fn () => $someIds('labels')), ...($maybe(40) ? $range(true) : []),
            ...$sometimes(20, 'min_amount', fn () => $pick([-50_000, 0, '-3000', 12.7, 'x', null, true, [1]])), ...$sometimes(20, 'max_amount', fn () => $pick([-5000, 0, '100000', null, '1e3', []])),
            'limit' => $maybe(80) ? mt_rand(1, 12) : $pick([1, 200, 0, 201, '7', 2.0, 2.5, 'x', '', null, [3], true]),
            ...$sometimes(4, 'account_ids', fn () => [$id('accounts'), $id('accounts')]), ...$sometimes(4, 'category_ids', fn () => [$id('categories')]),
        ]],
        'spending_by_category' => [4, fn (): array => [...$anyHour(), ...$sometimes(40, 'parent_category_id', fn () => $maybe(90) ? $id('categories') : $pick([null, ['a'], true, strtoupper($pick($ids['categories']))]))]],
        'spending_by_label' => [5, fn (): array => $maybe(94) ? $range(false, true) : ['from' => '2015-01-01', 'to' => $start]],
        'aggregate_transactions' => [10, fn (): array => $maybe(4) ? ['from' => '2015-01-01', 'to' => $start, 'group_by' => ['day']] : [
            ...$space(), ...$range(false, true), ...$sometimes(80, 'group_by', fn () => $list(['day', 'week', 'month', 'year', 'category', 'label', 'account', 'type'])),
            ...$sometimes(60, 'metrics', fn () => $list(['sum', 'count', 'avg', 'min', 'max'])),
            ...$sometimes(20, 'category_ids', fn () => $someIds('categories')), ...$sometimes(20, 'label_ids', fn () => $someIds('labels')), ...$sometimes(20, 'account_ids', fn () => $someIds('accounts')),
            ...$sometimes(30, 'include_subcategories', fn () => $pick([true, false, false, 'false', '1', 0, 'x'])), ...$sometimes(25, 'types', fn () => $list(['income', 'expense', 'transfer', 'savings', 'investment'])),
            ...$sometimes(20, 'query', fn () => $pick($maybe(85) ? array_slice($texts, 0, 6) : $texts)),
        ]],
        'get_cashflow' => [5, $anyHour],
        // 20270101 is a day of 1970, and every day since would fill the fixture.
        'get_net_worth' => [5, fn (): array => [...array_map(fn (mixed $bound): mixed => $bound === 20270101 ? '2027/3/4' : $bound, $anyHour()), ...$sometimes(70, 'granularity', fn () => $maybe(75) ? 'daily' : $pick(['monthly', 'weekly', null, '', ['daily']]))]],
        'get_forecast' => [7, fn (): array => [
            ...$space(), ...$sometimes(45, 'account', fn () => $maybe(85) ? $id('accounts') : $pick([null, ['a'], true])),
            ...$sometimes(60, 'horizon', fn () => $maybe(85) ? $pick([3, 6, 12]) : $pick(['6', 24, 3.0, null, 'x', [3], true])),
        ]],
        'get_credit_card_usage' => [1, fn (): array => []],
        'get_monthly_savings' => [1, fn (): array => []],
        'list_budgets' => [1, fn (): array => []],
        'list_savings_goals' => [2, $space],
    ];
    $asked = [];
    foreach ($calls as $tool => [$times, $arguments]) {
        for ($call = 0; $call < $times; $call++) {
            $asked[] = $ask($token, $tool, $arguments());
        }
    }
    // What chance reaches too seldom: a day's own transactions between bounds with a time of day, a
    // parent category with what is under it, and another member's rows of the space they share.
    foreach ([[' 18:30:00', ' 09:15:00'], ['T18:30:00Z', 'T09:15:00Z'], ['T23:30:00-05:00', 'T23:30:00-05:00']] as [$from, $to]) {
        $asked[] = $ask($token, 'search_transactions', ['from' => $busyDay.$from, 'to' => $busyDay.$to]);
    }
    // Days written as numbers.
    $asked[] = $ask($token, 'spending_by_category', ['from' => (int) str_replace('-', '', ForecastCalendar::monthStart($start, -3)), 'to' => (int) str_replace('-', '', $start)]);
    $parent = DB::table('categories as child')->join('categories as parent', 'parent.id', '=', 'child.parent_id')->join('transactions', 'transactions.category_id', '=', 'child.id')
        ->where('child.user_id', $user->id)->whereNull(['child.deleted_at', 'parent.deleted_at', 'transactions.deleted_at'])->orderBy('parent.id')->value('parent.id');
    $asked[] = $ask($token, 'aggregate_transactions', ['from' => ForecastCalendar::monthStart($start, -5), 'to' => $start, 'category_ids' => [$parent ?? $ids['categories'][0]]]);
    $theirs = fn (string $table): string => (string) DB::table($table)->where(['user_id' => $other->id, 'space_id' => $shared->id])->whereNull('deleted_at')->value('id');
    foreach (['account_ids' => 'accounts', 'category_ids' => 'categories', 'label_ids' => 'labels'] as $field => $table) {
        $asked[] = $ask($token, 'aggregate_transactions', ['space' => $shared->id, 'from' => ForecastCalendar::monthStart($start), 'to' => $start, $field => [$theirs($table)]]);
    }
    $asked[] = $ask($token, 'search_transactions', ['space' => $shared->id, 'label_ids' => [$theirs('labels')]]);
    $worlds[] = ['at' => $now->toIso8601ZuluString(), 'token' => $token, 'sql' => $sql, 'calls' => $asked];
    DB::rollBack();
}

echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

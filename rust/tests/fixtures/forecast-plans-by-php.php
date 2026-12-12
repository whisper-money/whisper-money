<?php

/*
 * Random forecast plans as PHP's ForecastPlanBuilder builds them, for
 * `forecast_plans_match_the_ones_php_builds` in `rust/tests/forecast_plan_parity.rs`. Each scenario is a
 * user (currency) with random accounts (every type, other currencies, shared ownership, archived,
 * deleted, saved forecast settings, balances, balance-only investments), a category tree (some
 * deleted), months of history (salaries, rent, weekly groceries, a yearly charge, irregular spend,
 * refunds, spikes, transfers between the user's accounts, uncategorized money, deleted rows),
 * budgets (fitting one parent, mixed, with labels, catch-alls, archived), forecast lines of every
 * frequency and source (versions, overrides, matches, archived ones), one-offs and estimate
 * adjustments. The fixture holds the rows as SQL inserts, so Rust replays them with the same ids,
 * and the plan PHP builds from them on several start days (month edges and leap days included),
 * for every included account and for one of them. It writes to a scratch database and rolls every
 * scenario back. Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/forecast-plans-by-php.php \
 *         > rust/tests/fixtures/forecast-plans-by-php.json
 */

use App\Enums\AccountType;
use App\Enums\BudgetPeriodType;
use App\Enums\CategoryType;
use App\Enums\ForecastEstimateKind;
use App\Enums\ForecastFrequency;
use App\Enums\ForecastItemSource;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Budget;
use App\Models\BudgetPeriod;
use App\Models\Category;
use App\Models\ForecastAccountSetting;
use App\Models\ForecastEstimateAdjustment;
use App\Models\ForecastExcludedTransaction;
use App\Models\ForecastItem;
use App\Models\ForecastItemOverride;
use App\Models\ForecastItemVersion;
use App\Models\ForecastMatch;
use App\Models\Label;
use App\Models\Space;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Forecast\Data\BalanceTrend;
use App\Services\Forecast\Data\CategoryEstimate;
use App\Services\Forecast\Data\MonthlyEstimate;
use App\Services\Forecast\Data\Occurrence;
use App\Services\Forecast\Data\ProjectionAccount;
use App\Services\Forecast\Data\TransferEstimate;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\ForecastPlanBuilder;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Queue;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

Queue::fake();
mt_srand(20261213);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;
$day = fn (string $from, int $spread): string => ForecastCalendar::addDays($from, mt_rand(-$spread, $spread));

/** The rows of `$table` matching `$column IN $values`, as one INSERT, or null when there are none. */
$insert = function (string $table, string $column, array $values): ?string {
    $rows = $values === [] ? collect() : DB::table($table)->whereIn($column, $values)->get();
    if ($rows->isEmpty()) {
        return null;
    }
    $pdo = DB::getPdo();
    // Generated columns can't be written.
    $generated = DB::table('information_schema.columns')->where('table_schema', DB::getDatabaseName())->where('table_name', $table)
        ->where('extra', 'like', '%GENERATED%')->pluck('COLUMN_NAME')->all();
    $columns = array_values(array_diff(array_keys((array) $rows->first()), $generated));
    $tuples = $rows->map(fn (object $row): string => '('.implode(', ', array_map(
        fn (string $column): string => $row->{$column} === null ? 'NULL' : $pdo->quote((string) $row->{$column}),
        $columns,
    )).')');

    return 'INSERT INTO `'.$table.'` (`'.implode('`, `', $columns).'`) VALUES '.$tuples->implode(', ');
};

$plan = function (User $user, string $spaceId, ?array $accountIds, string $start, int $horizon): array {
    $plan = app(ForecastPlanBuilder::class)->build($user, $spaceId, $accountIds, $horizon, $start);

    return [
        'input' => [
            'accounts' => array_map(fn (ProjectionAccount $account): array => $account->toArray(), $plan->input->accounts),
            'occurrences' => array_map(fn (Occurrence $occurrence): array => $occurrence->toArray(), $plan->input->occurrences),
            'estimates' => array_map(fn (MonthlyEstimate $estimate): array => $estimate->toArray(), $plan->input->estimates),
            'startDate' => $plan->input->startDate,
            'horizonMonths' => $plan->input->horizonMonths,
        ],
        'categoryEstimates' => array_map(fn (CategoryEstimate $estimate): array => [
            'accountId' => $estimate->accountId,
            'categoryId' => $estimate->categoryId,
            'month' => $estimate->month,
            'amount' => $estimate->amount,
            'basis' => $estimate->basis->value,
            'planned' => $estimate->planned,
            'spent' => $estimate->spent,
            'budgetAmount' => $estimate->budgetAmount,
            'kind' => $estimate->kind->value,
            'day' => $estimate->day,
            'profile' => $estimate->profile,
        ], $plan->categoryEstimates),
        'transferEstimates' => array_map(fn (TransferEstimate $estimate): array => (array) $estimate, $plan->transferEstimates),
        'trends' => array_map(fn (BalanceTrend $trend): array => $trend->toArray(), $plan->trends),
        'items' => $plan->items->modelKeys(),
        'names' => $plan->occurrenceNames(),
    ];
};

$currencies = ['EUR', 'USD', 'JPY'];
$scenarios = [];
for ($index = 0; $index < 16; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-01-01 00:00:00');

    $base = ForecastCalendar::monthStart($day('2027-06-15', 330));
    $starts = array_values(array_unique([
        ForecastCalendar::addDays($base, mt_rand(0, 27)),
        ForecastCalendar::horizonEnd($base, 1),
        $pick([$base, ForecastCalendar::monthStart($base, 1), '2028-02-29', '2027-12-31', ForecastCalendar::addDays(ForecastCalendar::monthStart($base, 1), mt_rand(0, 27))]),
    ]));
    sort($starts);
    $from = ForecastCalendar::monthStart($starts[0], -5);
    $to = ForecastCalendar::addDays(end($starts), 20);

    $currency = $pick($currencies);
    $user = User::factory()->create(['currency_code' => $currency, 'onboarded_at' => now()]);
    $spaceId = $user->activeSpace()->id;
    $owned = ['user_id' => $user->id, 'space_id' => $spaceId];

    $lowercased = fn (string $code): string => $maybe(15) ? strtolower($code) : $code;
    $accounts = [];
    foreach (range(0, mt_rand(1, 5)) as $position) {
        $type = $position === 0 ? AccountType::Checking : $pick(AccountType::cases());
        $accounts[] = Account::factory()->create([
            ...$owned,
            'type' => $type,
            'name' => $pick(['Daily', 'Payroll', 'Savings', 'Card', 'Broker', 'House', 'Loan', 'Pension']).' '.$position,
            // Some imports stored the code in lowercase; the forecast compares it case-insensitively.
            'currency_code' => $lowercased($maybe(80) ? $currency : $pick($currencies)),
            'ownership_percentage' => $maybe(15) ? 50 : 100,
            'position' => mt_rand(0, 3),
            'archived_at' => $maybe(8) ? $day($starts[0], 90).' 10:00:00' : null,
            'deleted_at' => $maybe(5) ? now() : null,
        ]);
    }
    foreach ($accounts as $account) {
        if ($maybe(30)) {
            ForecastAccountSetting::query()->create([
                'account_id' => $account->id,
                'included' => $maybe(70),
                'minimum_balance' => $maybe(50) ? mt_rand(0, 300_000) : null,
                'annual_rate_bps' => $maybe(50) ? mt_rand(-200, 900) : null,
            ]);
        }
        if ($maybe(70)) {
            for ($date = ForecastCalendar::monthStart($from, -9); $date <= $to; $date = ForecastCalendar::addDays($date, mt_rand(20, 70))) {
                AccountBalance::factory()->create(['account_id' => $account->id, 'balance_date' => $date, 'balance' => mt_rand(-200_000, 5_000_000)]);
            }
        }
    }

    $category = fn (CategoryType $type, ?Category $parent = null): Category => Category::factory()->create([
        ...$owned,
        'type' => $type,
        'parent_id' => $parent?->id,
        'name' => 'Category '.mt_rand(),
        'deleted_at' => $maybe(4) ? now() : null,
    ]);
    $parents = [];
    foreach ([CategoryType::Income, CategoryType::Expense, CategoryType::Expense, CategoryType::Expense, CategoryType::Transfer, CategoryType::Savings, CategoryType::Investment] as $type) {
        $parents[] = $parent = $category($type);
        foreach (range(1, mt_rand(0, 2)) as $child) {
            $parents[] = $nested = $category($type, $parent);
            if ($maybe(20)) {
                $parents[] = $category($type, $nested);
            }
        }
    }
    $ofType = fn (CategoryType $type): array => array_values(array_filter($parents, fn (Category $category): bool => $category->type === $type));
    $live = array_values(array_filter($accounts, fn (Account $account): bool => $account->deleted_at === null));
    // Balance-only accounts (an investment updated by hand) never move: their balances draw a trend.
    $moving = array_values(array_filter($live, fn (Account $account, int $position): bool => $position === 0 || $maybe(50), ARRAY_FILTER_USE_BOTH));
    $sameCurrency = array_values(array_filter($moving, fn (Account $account): bool => $account->currency_code === $moving[0]->currency_code));
    $usualTransfer = count($sameCurrency) > 1 && $maybe(70) ? [$sameCurrency[0], $sameCurrency[1], mt_rand(1, 40) * 2500, mt_rand(1, 28)] : null;
    $charge = fn (Account $account, string $date, int $amount, ?Category $category, bool $deleted = false): Transaction => Transaction::factory()->create([
        ...$owned,
        'account_id' => $account->id,
        'category_id' => $category?->id,
        'description' => 'Movement '.mt_rand(),
        'transaction_date' => $date,
        'amount' => $amount,
        'currency_code' => $account->currency_code,
        'notes' => null,
        'deleted_at' => $deleted ? now() : null,
    ]);

    $transactions = [];
    $payday = mt_rand(1, 31);
    for ($month = $from; $month <= $to; $month = ForecastCalendar::monthStart($month, 1)) {
        $salaryAccount = $pick($moving);
        $transactions[] = $charge($salaryAccount, ForecastCalendar::onDay($month, max(1, $payday + mt_rand(-2, 2))), mt_rand(150, 400) * 1000, $maybe(85) ? $pick($ofType(CategoryType::Income)) : null);
        $transactions[] = $charge($live[0], ForecastCalendar::onDay($month, mt_rand(1, 5)), -mt_rand(60, 120) * 1000, $pick($ofType(CategoryType::Expense)));
        for ($week = 0; $week < 4; $week++) {
            if ($maybe(80)) {
                $transactions[] = $charge($pick($moving), ForecastCalendar::onDay($month, 1 + 7 * $week + mt_rand(0, 6)), -mt_rand(500, 12_000) * 10, $maybe(80) ? $pick($ofType(CategoryType::Expense)) : null, $maybe(5));
            }
        }
        for ($count = mt_rand(0, 4); $count > 0; $count--) {
            $amount = $maybe(15) ? mt_rand(100, 5000) * 10 : -mt_rand(100, 30_000) * 10;
            $transactions[] = $charge($pick($moving), ForecastCalendar::onDay($month, mt_rand(1, 31)), $amount, $maybe(70) ? $pick($parents) : null);
        }
        if ($maybe(30)) {
            $transactions[] = $charge($pick($moving), ForecastCalendar::onDay($month, mt_rand(1, 31)), -mt_rand(1000, 9000) * 100, $pick($ofType(CategoryType::Expense)));
        }
        if ($usualTransfer !== null && $maybe(85)) {
            [$out, $in, $amount, $transferDay] = $usualTransfer;
            $date = ForecastCalendar::onDay($month, $transferDay + mt_rand(0, 2));
            $amount += $maybe(30) ? mt_rand(-5, 5) * 1000 : 0;
            [$out, $in] = $maybe(10) ? [$in, $out] : [$out, $in];
            $transactions[] = $charge($out, $date, -$amount, $maybe(30) ? $pick($ofType(CategoryType::Savings)) : null);
            $transactions[] = $charge($in, ForecastCalendar::addDays($date, mt_rand(0, 2)), $amount, null);
        }
        if (count($moving) > 1 && $maybe(60)) {
            [$out, $in] = array_values(collect($moving)->shuffle()->take(2)->all());
            $amount = $maybe(50) ? mt_rand(1, 20) * 5000 : mt_rand(1000, 90_000);
            $date = ForecastCalendar::onDay($month, mt_rand(1, 31));
            $transferCategory = $maybe(40) ? $pick([...$ofType(CategoryType::Transfer), ...$ofType(CategoryType::Savings), null]) : null;
            $transactions[] = $charge($out, $date, -$amount, $transferCategory);
            if ($maybe(85)) {
                $transactions[] = $charge($in, ForecastCalendar::addDays($date, mt_rand(0, 6)), $amount, $maybe(30) ? $transferCategory : null);
            }
        }
    }
    if ($maybe(50)) {
        $transactions[] = $charge($live[0], $day($from, 30), -mt_rand(30_000, 90_000), $pick($ofType(CategoryType::Expense)));
    }

    foreach ($accounts as $account) {
        if ($account->archived_at !== null) {
            $transactions[] = $charge($account, $account->archived_at->toDateString(), -mt_rand(1000, 90_000), $pick($ofType(CategoryType::Expense)));
            $transactions[] = $charge($account, ForecastCalendar::addDays($account->archived_at->toDateString(), -1), -mt_rand(1000, 90_000), $pick($ofType(CategoryType::Expense)));
        }
    }
    // The same user's money in another space never reaches this one's forecast.
    $otherSpace = Space::factory()->create(['owner_id' => $user->id]);
    $otherSpace->members()->attach($user->id, ['id' => (string) Illuminate\Support\Str::uuid7(), 'role' => 'owner']);
    $elsewhere = Account::factory()->create(['user_id' => $user->id, 'space_id' => $otherSpace->id, 'currency_code' => $currency]);
    foreach (range(0, mt_rand(0, 6)) as $count) {
        Transaction::factory()->create([
            'user_id' => $user->id,
            'space_id' => $otherSpace->id,
            'account_id' => $maybe(70) ? $elsewhere->id : $live[0]->id,
            'category_id' => $pick($ofType(CategoryType::Expense))?->id,
            'transaction_date' => $day($starts[0], 80),
            'amount' => -mt_rand(1000, 90_000),
            'currency_code' => $currency,
            'notes' => null,
        ]);
    }

    $label = Label::factory()->create([...$owned, 'deleted_at' => $maybe(30) ? now() : null]);
    foreach (range(0, mt_rand(0, 4)) as $count) {
        $budget = Budget::factory()->create([
            ...$owned,
            'period_type' => $maybe(80) ? BudgetPeriodType::Monthly : BudgetPeriodType::Weekly,
            'period_start_day' => 1,
            'is_catch_all' => $maybe(10),
            'archived_at' => $maybe(10) ? now() : null,
        ]);
        $expense = $ofType(CategoryType::Expense);
        $tracked = collect($expense)->shuffle()->take(mt_rand(1, 3))->pluck('id')->all();
        if ($maybe(25)) {
            $tracked[] = Category::factory()->create([...$owned, 'type' => CategoryType::Expense, 'name' => 'Trashed '.mt_rand(), 'deleted_at' => now()])->id;
        }
        $budget->categories()->sync($tracked);
        if ($maybe(15)) {
            $budget->labels()->sync([$label->id]);
        }
        foreach (range(0, mt_rand(0, 2)) as $period) {
            $start = ForecastCalendar::monthStart($starts[0], -$period);
            BudgetPeriod::factory()->create(['budget_id' => $budget->id, 'start_date' => $start, 'end_date' => ForecastCalendar::horizonEnd($start, 1), 'allocated_amount' => mt_rand(100, 2000) * 100]);
        }
    }

    foreach (range(0, mt_rand(0, 6)) as $count) {
        $frequency = $pick(ForecastFrequency::cases());
        $source = $pick(ForecastItemSource::cases());
        $item = ForecastItem::factory()->frequency($frequency)->create([
            ...$owned,
            'account_id' => $pick($accounts)->id,
            'destination_account_id' => $maybe(20) ? $pick($accounts)->id : null,
            'category_id' => $maybe(60) ? $pick($parents)->id : null,
            'anchor_date' => $day($starts[0], 200),
            'ends_on' => $maybe(20) ? $day($starts[0], 200) : null,
            'source' => $source,
            'archived_at' => $maybe(10) ? now() : null,
            'deleted_at' => $maybe(5) ? now() : null,
        ]);
        foreach (range(0, mt_rand(0, 2)) as $version) {
            ForecastItemVersion::query()->updateOrCreate(['forecast_item_id' => $item->id, 'effective_from' => $day($item->anchor_date->toDateString(), 200)], ['amount' => -mt_rand(-300, 1500) * 100]);
        }
        if ($maybe(30)) {
            $scheduled = (string) ($frequency === ForecastFrequency::Once ? $item->anchor_date->toDateString() : $frequency->occurrence($item->anchor_date->toDateString(), mt_rand(0, 8)));
            ForecastItemOverride::query()->create(['forecast_item_id' => $item->id, 'occurrence_date' => $scheduled, 'amount' => $maybe(50) ? -mt_rand(1, 900) * 100 : null, 'moved_to' => $maybe(40) ? $day($scheduled, 20) : null, 'skipped' => $maybe(20)]);
        }
        foreach (collect($transactions)->shuffle()->take(mt_rand(0, 3)) as $paid) {
            if (ForecastMatch::query()->where('transaction_id', $paid->id)->exists()) {
                continue;
            }
            ForecastMatch::factory()->create(['forecast_item_id' => $item->id, 'transaction_id' => $paid->id, 'occurrence_date' => $paid->transaction_date]);
        }
    }
    foreach (collect($transactions)->shuffle()->take(mt_rand(0, 3)) as $oneOff) {
        ForecastExcludedTransaction::factory()->create(['transaction_id' => $oneOff->id]);
    }
    foreach (range(0, mt_rand(0, 3)) as $count) {
        $startsOn = $day($starts[0], 90);
        ForecastEstimateAdjustment::query()->create([
            ...$owned,
            'account_id' => $pick($accounts)->id,
            'category_id' => $maybe(70) ? $pick($parents)->id : null,
            'kind' => $pick(ForecastEstimateKind::cases()),
            'starts_on' => $startsOn,
            'ends_on' => $maybe(40) ? $day($startsOn, 60) : null,
            'amount' => mt_rand(-100, 3000) * 100,
        ]);
    }

    $accountIds = [...array_map(fn (Account $account): string => $account->id, $accounts), $elsewhere->id];
    $transactionIds = Transaction::withTrashed()->where('user_id', $user->id)->pluck('id')->all();
    $budgetIds = Budget::withTrashed()->where('user_id', $user->id)->pluck('id')->all();
    $itemIds = ForecastItem::withTrashed()->where('user_id', $user->id)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', [$user->id]),
        $insert('spaces', 'id', [$spaceId, $otherSpace->id]),
        $insert('space_user', 'space_id', [$spaceId, $otherSpace->id]),
        $insert('accounts', 'id', $accountIds),
        $insert('account_balances', 'account_id', $accountIds),
        $insert('categories', 'user_id', [$user->id]),
        $insert('labels', 'user_id', [$user->id]),
        $insert('transactions', 'id', $transactionIds),
        $insert('label_transaction', 'transaction_id', $transactionIds),
        $insert('budgets', 'id', $budgetIds),
        $insert('budget_category', 'budget_id', $budgetIds),
        $insert('budget_label', 'budget_id', $budgetIds),
        $insert('budget_periods', 'budget_id', $budgetIds),
        $insert('forecast_account_settings', 'account_id', $accountIds),
        $insert('forecast_items', 'id', $itemIds),
        $insert('forecast_item_versions', 'forecast_item_id', $itemIds),
        $insert('forecast_item_overrides', 'forecast_item_id', $itemIds),
        $insert('forecast_matches', 'forecast_item_id', $itemIds),
        $insert('forecast_excluded_transactions', 'transaction_id', $transactionIds),
        $insert('forecast_estimate_adjustments', 'user_id', [$user->id]),
    ]));

    $user = $user->fresh();
    $plans = [];
    foreach ($starts as $start) {
        $horizon = mt_rand(1, 13);
        $plans[] = ['start' => $start, 'horizon' => $horizon, 'accountIds' => null, 'plan' => $plan($user, $spaceId, null, $start, $horizon)];
        $one = [$pick(array_map(fn (Account $account): string => $account->id, $accounts))];
        $plans[] = ['start' => $start, 'horizon' => $horizon, 'accountIds' => $one, 'plan' => $plan($user, $spaceId, $one, $start, $horizon)];
    }

    $scenarios[] = ['user' => $user->id, 'space' => $spaceId, 'sql' => $sql, 'plans' => $plans];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

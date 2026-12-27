<?php

/*
 * Random monthly savings goals as PHP plays them out, for
 * `monthly_savings_goals_match_the_ones_php_plays_out` in `rust/tests/savings_goals.rs`. Each scenario
 * is an owner (timezone, currency), income and contributions over the months around the goal (some
 * in another currency, some deleted, some dated in months already closed), and what happens to the
 * goal over time: created, the daily command run now and then, its target edited, maybe archived.
 * The fixture holds the inputs, the months PHP stored and `MonthlySavingsGoalStats::forGoal()` at
 * the end. It writes to a scratch database and rolls every scenario back. Regenerate from the
 * repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/monthly-savings-by-php.php \
 *         > rust/tests/fixtures/monthly-savings-by-php.json
 */

use App\Enums\AccountType;
use App\Enums\CategoryType;
use App\Models\Account;
use App\Models\Category;
use App\Models\ExchangeRate;
use App\Models\Transaction;
use App\Models\User;
use App\Services\SavingsGoals\MonthlySavingsGoalStats;
use App\Services\SavingsGoals\SavingsGoalPeriodService;
use App\Services\SavingsGoals\SavingsGoalService;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

// A rate the fixture forgot would reach the currency API instead.
Http::preventStrayRequests();

mt_srand(20261211);
$pick = fn (array $from) => $from[array_rand($from)];
$at = fn (CarbonImmutable $moment): string => $moment->utc()->format('Y-m-d\TH:i:s\Z');
$timezones = [null, 'UTC', 'America/Argentina/Buenos_Aires', 'Asia/Tokyo', 'Europe/Madrid', 'Pacific/Auckland'];

$scenarios = [];
for ($index = 0; $index < 60; $index++) {
    DB::beginTransaction();

    $now = CarbonImmutable::parse('2026-03-01 00:00:00', 'UTC')->addSeconds(mt_rand(0, 300 * 86400));
    $created = $now->subSeconds(mt_rand(0, 240 * 86400));
    $currency = $pick(['EUR', 'USD']);
    $foreign = $currency === 'EUR' ? 'USD' : 'EUR';
    $scenario = [
        'timezone' => $pick($timezones),
        'currency' => $currency,
        'created' => $at($created),
        'now' => $at($now),
        'rates' => [],
        'accounts' => [
            ['type' => 'checking', 'currency' => $currency],
            ['type' => 'savings', 'currency' => $currency],
            ['type' => 'checking', 'currency' => $foreign],
        ],
        'transactions' => [],
        'target' => mt_rand(0, 1) === 0
            ? ['type' => 'amount', 'amount' => mt_rand(0, 6) === 0 ? 0 : mt_rand(1, 80) * 5000, 'rate' => null]
            : ['type' => 'income_rate', 'amount' => null, 'rate' => (string) (mt_rand(1, 5000) / 100)],
        'actions' => [],
    ];

    // Income, spending and contributions from six months before the goal to the end.
    $first = $created->subMonthsNoOverflow(6)->startOfMonth();
    for ($month = $first; $month <= $now; $month = $month->addMonthNoOverflow()) {
        $scenario['rates'][] = ['date' => $month->toDateString(), 'eur' => ['usd' => mt_rand(80, 130) / 100], 'usd' => ['eur' => mt_rand(80, 130) / 100]];
        $last = min($now->timestamp, $month->endOfMonth()->timestamp);
        $day = fn () => CarbonImmutable::createFromTimestamp(mt_rand($month->timestamp, $last), 'UTC')->toDateString();
        for ($count = mt_rand(0, 3); $count > 0; $count--) {
            $abroad = mt_rand(0, 3) === 0;
            $scenario['transactions'][] = [
                'account' => $abroad ? 2 : 0,
                'category' => 'income',
                'amount' => mt_rand(1, 400) * 1000,
                'date' => $abroad ? $month->toDateString() : $day(),
                'deleted' => mt_rand(0, 9) === 0,
                'tagged' => false,
            ];
        }
        for ($count = mt_rand(0, 2); $count > 0; $count--) {
            $scenario['transactions'][] = ['account' => 0, 'category' => mt_rand(0, 1) ? 'expense' : null, 'amount' => -mt_rand(1, 200) * 1000, 'date' => $day(), 'deleted' => false, 'tagged' => false];
        }
        if ($month >= $created->subMonthNoOverflow()->startOfMonth()) {
            for ($count = mt_rand(0, 3); $count > 0; $count--) {
                $onSavings = mt_rand(0, 1) === 1;
                $amount = mt_rand(1, 60) * 1000 * (mt_rand(0, 5) === 0 ? -1 : 1);
                $scenario['transactions'][] = ['account' => $onSavings ? 1 : 0, 'category' => null, 'amount' => $onSavings ? $amount : -$amount, 'date' => $day(), 'deleted' => mt_rand(0, 12) === 0, 'tagged' => true];
            }
        }
    }

    // What happens to the goal after it is created.
    $moment = $created;
    while (true) {
        $moment = $moment->addSeconds(mt_rand(3600, 25 * 86400));
        if ($moment > $now) {
            break;
        }
        $roll = mt_rand(0, 99);
        if ($roll < 70) {
            $scenario['actions'][] = ['at' => $at($moment), 'op' => 'advance'];
        } elseif ($roll < 92) {
            $scenario['actions'][] = ['at' => $at($moment), 'op' => 'edit', 'target' => mt_rand(0, 1) === 0
                ? ['type' => 'amount', 'amount' => mt_rand(1, 80) * 5000, 'rate' => null]
                : ['type' => 'income_rate', 'amount' => null, 'rate' => (string) (mt_rand(1, 5000) / 100)]];
        } else {
            $scenario['actions'][] = ['at' => $at($moment), 'op' => 'archive'];
            break;
        }
    }

    // Played out.
    Carbon::setTestNow($created->subDays(400));
    $user = User::factory()->create(['onboarded_at' => now(), 'currency_code' => $currency, 'timezone' => $scenario['timezone']]);
    $space = $user->activeSpace();
    foreach ($scenario['rates'] as $rates) {
        foreach (['eur', 'usd'] as $base) {
            ExchangeRate::query()->create(['base_currency' => $base, 'date' => $rates['date'], 'rates' => $rates[$base]]);
        }
    }
    $accounts = array_map(fn (array $account) => Account::factory()->create([
        'user_id' => $user->id,
        'space_id' => $space->id,
        'type' => AccountType::from($account['type']),
        'currency_code' => $account['currency'],
    ]), $scenario['accounts']);
    $categories = [
        'income' => Category::factory()->create(['user_id' => $user->id, 'space_id' => $space->id, 'type' => CategoryType::Income]),
        'expense' => Category::factory()->create(['user_id' => $user->id, 'space_id' => $space->id, 'type' => CategoryType::Expense]),
    ];
    $rows = array_map(fn (array $row) => Transaction::factory()->create([
        'user_id' => $user->id,
        'space_id' => $space->id,
        'account_id' => $accounts[$row['account']]->id,
        'category_id' => $row['category'] === null ? null : $categories[$row['category']]->id,
        'currency_code' => $scenario['accounts'][$row['account']]['currency'],
        'amount' => $row['amount'],
        'transaction_date' => $row['date'],
        'deleted_at' => $row['deleted'] ? now() : null,
    ]), $scenario['transactions']);

    Carbon::setTestNow($created);
    $goal = app(SavingsGoalService::class)->createFromInput($user, [
        'name' => "Goal {$index}",
        'kind' => 'monthly',
        'monthly_target_type' => $scenario['target']['type'],
        'monthly_target_amount' => $scenario['target']['amount'],
        'monthly_target_rate' => $scenario['target']['rate'],
        'notify_on_month_end_reminder' => true,
    ]);
    foreach ($scenario['transactions'] as $position => $row) {
        if ($row['tagged']) {
            $rows[$position]->labels()->attach($goal->label_id);
        }
    }

    foreach ($scenario['actions'] as $action) {
        Carbon::setTestNow(CarbonImmutable::parse($action['at']));
        $goal = $goal->fresh();
        match ($action['op']) {
            'advance' => app(SavingsGoalPeriodService::class)->advance($goal),
            'edit' => app(SavingsGoalService::class)->update($goal, [
                'monthly_target_type' => $action['target']['type'],
                'monthly_target_amount' => $action['target']['amount'],
                'monthly_target_rate' => $action['target']['rate'],
            ]),
            'archive' => app(SavingsGoalService::class)->archive($goal),
        };
    }

    Carbon::setTestNow($now);
    $goal = $goal->fresh();
    $scenario['expected'] = [
        'periods' => $goal->periods()->orderBy('month')->get()->map(fn ($period) => [
            'month' => $period->month->toDateString(),
            'target_type' => $period->target_type->value,
            'target_amount' => $period->target_amount,
            'resolved_target_amount' => $period->resolved_target_amount,
            'income_base' => $period->income_base,
            'closed' => $period->closed_at !== null,
        ])->all(),
        'monthly' => app(MonthlySavingsGoalStats::class)->forGoal($goal),
    ];
    $scenarios[] = $scenario;

    DB::rollBack();
}

echo json_encode($scenarios, JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE), "\n";

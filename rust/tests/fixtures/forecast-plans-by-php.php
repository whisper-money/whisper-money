<?php

/*
 * Random forecast plans as PHP's ForecastPlanBuilder builds them, for
 * `forecast_plans_match_the_ones_php_builds` in `rust/tests/forecast_plan_parity.rs`: for each
 * scenario of `forecast-scenarios.php`, the plan on several start days, for every included account
 * and for one of them. It writes to a scratch database and rolls every scenario back. Regenerate
 * from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/forecast-plans-by-php.php \
 *         > rust/tests/fixtures/forecast-plans-by-php.json
 */

use App\Models\User;
use App\Services\Forecast\Data\BalanceTrend;
use App\Services\Forecast\Data\CategoryEstimate;
use App\Services\Forecast\Data\MonthlyEstimate;
use App\Services\Forecast\Data\Occurrence;
use App\Services\Forecast\Data\ProjectionAccount;
use App\Services\Forecast\Data\TransferEstimate;
use App\Services\Forecast\ForecastPlanBuilder;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;

require __DIR__.'/forecast-scenarios.php';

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

$scenarios = [];
for ($index = 0; $index < 16; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts, 'accountIds' => $accountIds, 'sql' => $sql] = $seedScenario();

    $plans = [];
    foreach ($starts as $start) {
        $horizon = mt_rand(1, 13);
        $plans[] = ['start' => $start, 'horizon' => $horizon, 'accountIds' => null, 'plan' => $plan($user, $spaceId, null, $start, $horizon)];
        $one = [$pick($accountIds)];
        $plans[] = ['start' => $start, 'horizon' => $horizon, 'accountIds' => $one, 'plan' => $plan($user, $spaceId, $one, $start, $horizon)];
    }

    $scenarios[] = ['user' => $user->id, 'space' => $spaceId, 'sql' => $sql, 'plans' => $plans];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

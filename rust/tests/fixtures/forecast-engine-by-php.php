<?php

/*
 * Random forecasts as PHP's engine works them out, for
 * `forecast_engine_matches_php_on_random_scenarios` in `rust/tests/forecast_engine.rs`. Each
 * scenario is a few accounts (balances, yearly rates, wanted minimums, balance trends) and lines
 * of every frequency (versions, ends, transfers, overrides that change, skip or move an
 * occurrence), monthly estimates (income on a day, spend by a profile or evenly, some negative),
 * a start date (month edges and leap days included) and a horizon. The fixture holds the inputs,
 * the occurrences OccurrenceExpander expands, ForecastProjector's projection and
 * ForecastAlertEvaluator's verdicts on it, plus random BalanceTrendFitter fits. Pure: no database.
 * Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/forecast-engine-by-php.php > rust/tests/fixtures/forecast-engine-by-php.json
 */

use App\Enums\AccountType;
use App\Enums\ForecastFrequency;
use App\Services\Forecast\BalanceTrendFitter;
use App\Services\Forecast\Data\ExpandableItem;
use App\Services\Forecast\Data\Occurrence;
use App\Services\Forecast\Data\ProjectionInput;
use App\Services\Forecast\ForecastAlertEvaluator;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\ForecastProjector;
use App\Services\Forecast\OccurrenceExpander;
use Illuminate\Contracts\Console\Kernel;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261212);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;
$day = fn (string $from, int $spread): string => ForecastCalendar::addDays($from, mt_rand(-$spread, $spread));

$starts = ['2027-01-01', '2027-01-31', '2027-02-28', '2028-02-29', '2027-03-31', '2027-10-31', '2027-12-31', '2027-06-15', '2026-11-30', '2028-03-01'];
$frequencies = array_map(fn (ForecastFrequency $frequency): string => $frequency->value, ForecastFrequency::cases());

$scenarios = [];
for ($index = 0; $index < 200; $index++) {
    $start = $maybe(50) ? $pick($starts) : $day('2027-06-15', 500);
    $horizon = mt_rand(1, 14);
    $end = ForecastCalendar::horizonEnd($start, $horizon);

    $accounts = [];
    for ($a = 0, $count = mt_rand(0, 4); $a < $count; $a++) {
        $trended = $maybe(20);
        $accounts[] = [
            'id' => "account-{$a}",
            'openingBalance' => mt_rand(-500_000, 3_000_000),
            'annualRateBps' => $maybe(30) ? mt_rand(-500, 1500) : null,
            'minimumBalance' => $maybe(30) ? mt_rand(0, 200_000) : null,
            'trendSlope' => $trended ? mt_rand(-50_000, 80_000) : null,
            'trendBand' => $trended ? mt_rand(0, 40_000) : null,
        ];
    }
    $ids = array_merge(array_column($accounts, 'id'), ['elsewhere']);

    $items = [];
    for ($i = 0, $count = mt_rand(0, 12); $i < $count; $i++) {
        $frequency = $pick($frequencies);
        $anchor = $day($start, 400);
        $versions = [];
        for ($v = 0, $versionCount = mt_rand(0, 3); $v < $versionCount; $v++) {
            $versions[] = ['effectiveFrom' => $day($anchor, 300), 'amount' => mt_rand(-300_000, 400_000)];
        }
        $overrides = [];
        for ($o = 0, $overrideCount = $maybe(40) ? mt_rand(1, 4) : 0; $o < $overrideCount; $o++) {
            $scheduled = (string) ($frequency === 'once' ? $anchor : ForecastFrequency::from($frequency)->occurrence($anchor, mt_rand(0, 20)));
            $overrides[$scheduled] = [
                'occurrenceDate' => $scheduled,
                'amount' => $maybe(40) ? mt_rand(-200_000, 200_000) : null,
                'movedTo' => $maybe(40) ? $day($scheduled, 45) : null,
                'skipped' => $maybe(20),
            ];
        }
        $source = $pick($ids);
        $items[] = [
            'id' => sprintf('item-%02d', mt_rand(0, 99)),
            'accountId' => $source,
            'destinationAccountId' => count($ids) > 1 && $maybe(25) ? $pick(array_values(array_diff($ids, [$source]))) : null,
            'frequency' => $frequency,
            'anchorDate' => $anchor,
            'endsOn' => $maybe(25) ? $day($anchor, 400) : null,
            'versions' => $versions,
            'overrides' => array_values($overrides),
        ];
    }

    $estimates = [];
    for ($e = 0, $count = $accounts === [] ? 0 : mt_rand(0, 10); $e < $count; $e++) {
        $income = $maybe(30);
        $profile = null;
        if (! $income && $maybe(50)) {
            $profile = array_map(fn (): int => $maybe(70) ? mt_rand(-50, 900) : 0, range(1, 31));
        }
        $estimates[] = [
            'accountId' => $pick(array_column($accounts, 'id')),
            'month' => ForecastCalendar::monthKey(ForecastCalendar::monthStart($start, mt_rand(0, $horizon))),
            'amount' => mt_rand(-20_000, 500_000),
            'kind' => $income ? 'income' : 'expense',
            'categoryId' => $maybe(50) ? 'category-'.mt_rand(1, 5) : null,
            'day' => $income || $maybe(10) ? mt_rand(-2, 33) : null,
            'profile' => $profile,
        ];
    }

    $occurrences = array_map(
        fn (Occurrence $occurrence): array => $occurrence->toArray(),
        (new OccurrenceExpander)->expand(array_map(ExpandableItem::fromArray(...), $items), $start, $end),
    );
    $input = ['accounts' => $accounts, 'occurrences' => $occurrences, 'estimates' => $estimates, 'startDate' => $start, 'horizonMonths' => $horizon];
    $projection = (new ForecastProjector)->project(ProjectionInput::fromArray($input));

    $evaluator = new ForecastAlertEvaluator;
    $alerts = array_map(function (array $account) use ($evaluator, $pick, $maybe): array {
        $type = $pick(AccountType::cases());
        $minimum = $maybe(50) ? mt_rand(0, 300_000) : null;
        $threshold = $evaluator->threshold($type, $minimum);
        $visible = array_slice($account['months'], 0, mt_rand(1, count($account['months'])));

        return [
            'type' => $type->value,
            'minimumBalance' => $minimum,
            'threshold' => $threshold,
            'visible' => count($visible),
            'evaluation' => $evaluator->evaluate($visible, $threshold),
            'levels' => array_map(fn (array $month): ?string => $evaluator->levelOf($month, $threshold)?->value, $account['months']),
            'strongCount' => $evaluator->strongCount($account['months'], $threshold),
        ];
    }, $projection['accounts']);

    $scenarios[] = [
        'items' => $items,
        'input' => $input,
        'occurrences' => $occurrences,
        'projection' => $projection,
        'alerts' => $alerts,
    ];
}

$trends = [];
for ($index = 0; $index < 200; $index++) {
    $balances = [];
    $base = mt_rand(-5_000_000, 50_000_000);
    $slope = mt_rand(-400_000, 400_000);
    foreach (range(0, 11) as $month) {
        if ($maybe(75)) {
            $balances[$month] = $base + $slope * $month + mt_rand(-300_000, 300_000);
        }
    }
    $trend = (new BalanceTrendFitter)->fit($balances);
    $trends[] = ['balances' => (object) $balances, 'trend' => $trend->toArray()];
}

echo json_encode(['scenarios' => $scenarios, 'trends' => $trends], JSON_THROW_ON_ERROR), "\n";

<?php

/*
 * What PHP's forecast backtester observes in random users, for `forecast_backtest_parity.rs`: on
 * top of each scenario of `forecast-scenarios.php`, for several "today" dates and cut-off counts,
 * the observations of each space (what the forecast, the flat balance and the net-flow baseline
 * said next to what happened) and the aggregate rows over all of them. Regenerate from the
 * repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/forecast-backtest-by-php.php \
 *         > rust/tests/fixtures/forecast-backtest-by-php.json
 */

use App\Models\Account;
use App\Services\Forecast\Backtest\BacktestObservation;
use App\Services\Forecast\Backtest\BacktestReport;
use App\Services\Forecast\Backtest\BacktestSeries;
use App\Services\Forecast\Backtest\ForecastBacktester;
use App\Services\Forecast\ForecastAccounts;
use App\Services\Forecast\ForecastCalendar;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261219);

$shape = fn (BacktestObservation $o): array => (fn (): array => [
    'series' => $this->series, 'horizon' => $this->horizon, 'forecast' => $this->forecast,
    'actual' => $this->actual, 'band' => $this->band, 'floor' => $this->floor,
])->call($o);

$scenarios = [];
for ($index = 0; $index < 16; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts, 'sql' => $sql] = $seedScenario();

    $runs = [];
    foreach (range(1, 3) as $run) {
        $today = ForecastCalendar::addDays(ForecastCalendar::monthStart($starts[0], mt_rand(1, 4)), mt_rand(0, 27));
        $perHorizon = mt_rand(1, 4);
        $cutoffs = ForecastBacktester::cutoffs($today, $perHorizon);
        $actualsEnd = ForecastCalendar::previousDay(ForecastCalendar::monthStart($today));
        $observations = [];
        foreach (app(ForecastAccounts::class)->spaceIds($user) as $space) {
            foreach (app(ForecastBacktester::class)->observe($user->fresh(), $space, $cutoffs, $actualsEnd) as $observation) {
                $observations[] = $observation;
            }
        }
        $report = new BacktestReport;
        $report->add($observations);

        $runs[] = [
            'today' => $today,
            'perHorizon' => $perHorizon,
            'cutoffs' => $cutoffs,
            'observations' => array_map($shape, $observations),
            'balances' => $report->rows(BacktestSeries::BALANCES),
            'flows' => $report->rows(BacktestSeries::FLOWS),
        ];
    }

    $scenarios[] = ['user' => $user->id, 'sql' => $sql, 'runs' => $runs];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION), "\n";

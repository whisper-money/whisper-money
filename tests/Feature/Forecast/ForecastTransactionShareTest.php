<?php

use App\Enums\AccountType;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Category;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Forecast\Backtest\BacktestObservation;
use App\Services\Forecast\Backtest\BacktestSeries;
use App\Services\Forecast\Backtest\ForecastBacktester;
use App\Services\Forecast\Data\RecurringCharge;
use App\Services\Forecast\ForecastHistory;
use App\Services\Forecast\ForecastPastMonths;
use App\Services\Forecast\ForecastUncategorizedShare;
use App\Services\Forecast\RecurringCharges;
use App\Services\Forecast\SpikeDetector;

/**
 * The forecast services that weigh rows in PHP read a transaction's own
 * share over its account's: effective share = override ?? account share ??
 * 100. Each case books one 4,000 charge and expects the owner's slice of it.
 * Today is 26 Nov 2026.
 */
const SHARED_CHARGE = 400000;

dataset('transaction shares', [
    'override on a 100 % account' => [100, 25, 100000],
    'override on a 50 % account' => [50, 80, 320000],
    'a 0 % override' => [50, 0, 0],
    'no override inherits the account' => [50, null, 200000],
]);

beforeEach(function () {
    $this->travelTo('2026-11-26 12:00:00');
    $this->user = User::factory()->create(['currency_code' => 'EUR']);
    $this->spaceId = $this->user->current_space_id;
    $this->food = forecastExpenseCategory($this->user);
    $this->groceries = forecastExpenseCategory($this->user, $this->food);
});

function sharedForecastAccount(User $user, int $accountShare): Account
{
    return Account::factory()->create(['type' => AccountType::Checking, 'user_id' => $user->id, 'currency_code' => 'EUR', 'ownership_percentage' => $accountShare]);
}

function sharedForecastCharge(Account $account, string $date, ?Category $category, int|float|null $override): Transaction
{
    return forecastCharge($account, $date, -SHARED_CHARGE, 'COMPRA COMPARTIDA', $category, ['ownership_percentage' => $override]);
}

it('reads the transaction\'s own share from the history, not only its account\'s', function (int $accountShare, ?int $override, int $owned) {
    $account = sharedForecastAccount($this->user, $accountShare);
    sharedForecastCharge($account, '2026-11-10', $this->groceries, $override);

    $rows = app(ForecastHistory::class)->transactions($this->user, $this->spaceId, '2026-11-01', '2026-11-26');

    // A select that dropped the column would read as null and fall back to the account share.
    expect($rows)->toHaveCount(1)
        ->and(array_key_exists('ownership_percentage', $rows[0]->getAttributes()))->toBeTrue()
        ->and($rows[0]->relationLoaded('account'))->toBeTrue()
        ->and($rows[0]->ownerShareOf($rows[0]->amount))->toBe(-$owned);
})->with('transaction shares');

it('counts the owner\'s share of each transaction in the past months', function (int $accountShare, ?int $override, int $owned) {
    $account = sharedForecastAccount($this->user, $accountShare);
    sharedForecastCharge($account, '2026-11-10', $this->groceries, $override);

    $months = app(ForecastPastMonths::class)->forAccount($this->user, $this->spaceId, $account, '2026-11-26');

    expect(end($months))->month->toBe('2026-11')->expenses->toBe($owned)->income->toBe(0);
})->with('transaction shares');

it('weighs the uncategorized money by each transaction\'s share', function (int $accountShare, ?int $override, int $owned) {
    $account = sharedForecastAccount($this->user, $accountShare);
    sharedForecastCharge($account, '2026-10-10', null, $override);
    forecastCharge($account, '2026-10-12', -10000, 'MERCADONA', $this->groceries);

    $share = app(ForecastUncategorizedShare::class)->for($this->user, $this->spaceId, [$account->id], '2026-11-26');

    // A 0 % row moved nothing of the user's, so nothing is left to warn about.
    expect($share)->toBe($owned === 0 ? null : [
        'count' => 1,
        'monthlyAmount' => intdiv($owned, 3),
        'currencyCode' => 'EUR',
        'from' => '2026-08-01',
        'to' => '2026-10-31',
        'accountIds' => [$account->id],
    ]);
})->with('transaction shares');

it('judges a spike on the owner\'s share of the charge', function (int $accountShare, ?int $override, int $owned) {
    $own = sharedForecastAccount($this->user, 100);
    foreach (['2026-05', '2026-06', '2026-07', '2026-08', '2026-09', '2026-10'] as $month) {
        foreach ([3, 10, 17, 24] as $day) {
            forecastCharge($own, sprintf('%s-%02d', $month, $day), -8000 - $day * 10, 'MERCADONA', $this->groceries);
        }
    }
    $charge = sharedForecastCharge(sharedForecastAccount($this->user, $accountShare), '2026-11-20', $this->groceries, $override);

    $spikes = app(SpikeDetector::class)->detect($this->user, $this->spaceId, '2026-11-26');

    // The baseline: a p95 of 82.40 and a monthly median of 325.40, so anything above 976.20 is a spike.
    expect(array_map(fn ($spike): array => [$spike->transactionId, $spike->amount], $spikes))
        ->toBe($owned === 0 ? [] : [[$charge->id, $owned]]);
})->with('transaction shares');

it('measures the backtest against the owner\'s share of what really moved', function (int $accountShare, ?int $override, int $owned) {
    $account = sharedForecastAccount($this->user, $accountShare);
    AccountBalance::factory()->create(['account_id' => $account->id, 'balance_date' => '2026-06-30', 'balance' => 1000000]);
    sharedForecastCharge($account, '2026-10-10', $this->groceries, $override);

    $observations = app(ForecastBacktester::class)->observe($this->user, $this->spaceId, ['2026-10-01' => [1]], '2026-10-31');
    $spend = collect($observations)->first(fn (BacktestObservation $observation): bool => $observation->series === BacktestSeries::EXPENSE_MONTH);

    // Nothing forecast and nothing of the user's spent leaves no observation.
    expect($spend?->actual)->toBe($owned === 0 ? null : $owned);
})->with('transaction shares');

it('keeps no share-weighted amount in the cached recurring charges, so a share change needs no forget', function () {
    $account = sharedForecastAccount($this->user, 50);
    $netflix = forecastMonthlyCharges($account, '2026-06-15', 6, -1099, 'NETFLIX.COM', $this->groceries);
    $charges = fn (?string $today = null): array => array_map(
        fn (RecurringCharge $charge): array => $charge->toArray(),
        app(RecurringCharges::class)->for($this->user, $this->spaceId, $today),
    );

    $cached = $charges();
    foreach ($netflix as $transaction) {
        $transaction->update(['ownership_percentage' => 0]);
    }

    // The charge is what the bank bills, whatever slice of it is the user's.
    expect($cached)->toHaveCount(1)
        ->and($cached[0]['amount'])->toBe(1099)
        ->and($charges())->toBe($cached)
        ->and($charges('2026-11-26'))->toBe($cached);
});

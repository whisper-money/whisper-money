<?php

namespace App\Services\AiConnector;

use App\Models\User;
use App\Services\CategorySpendingService;
use App\Services\PeriodComparator;
use App\Support\Money;
use Carbon\Carbon;

/**
 * The top-level expense category that rose most this month, up to the user's
 * today, against the same days of last month, with its last six months.
 *
 * A rise is only told when it is clear. All of:
 *
 * - at least a week into the month, so one early bill is not a trend;
 * - every account with movements has some from before last month, so one
 *   added or imported halfway through it is not read as a rise;
 * - something spent on the category in the same days of last month;
 * - at least 20 % more than then;
 * - at least 20 units of the user's currency more;
 * - at least 3 % of everything categorized in those days, which keeps the
 *   floor meaningful in currencies where 20 units is small change;
 * - more than what was left uncategorized in those days, so that having
 *   sorted more movements since is not read as spending more.
 *
 * Amounts are in the user's currency by the dashboard's own rules
 * ({@see CategorySpendingService::topLevelExpense()}). Movements dated after
 * today are left out of this month's figures.
 */
class SpendingRise
{
    /** How many months the finding shows, the current one included. */
    private const MONTHS = 6;

    private const MIN_DAYS_INTO_MONTH = 7;

    private const MIN_RISE_PERCENT = 20;

    private const MIN_RISE_MAJOR_UNITS = 20;

    private const MIN_SHARE_PERCENT = 3;

    public function __construct(private CategorySpendingService $spending) {}

    /**
     * `highest_since` is the month the current one is the highest since, or
     * null when that would not be saying much ({@see self::highestSince()}).
     *
     * @return array{category: array{name: string, color: string}, currency_code: string, rise: int, months: list<array{month: string, amount: int}>, highest_since: string|null}|null
     */
    public function for(User $user): ?array
    {
        $today = $user->localToday();

        if ($today->day < self::MIN_DAYS_INTO_MONTH || ! $this->everyAccountPredatesLastMonth($user, $today)) {
            return null;
        }

        ['categories' => $spent, 'uncategorized' => $uncategorized] = $this->spending->topLevelExpense($user, $this->periods($today));
        $rises = $this->clearRises($spent, $uncategorized['last_same_days'], $user->currency_code);

        if ($rises === []) {
            return null;
        }

        $categoryId = array_key_first($rises);
        $category = $user->categories()->findOrFail($categoryId);
        $months = $this->months($spent[$categoryId], $today);

        return [
            'category' => ['name' => $category->name, 'color' => $category->color],
            'currency_code' => $user->currency_code,
            'rise' => $rises[$categoryId],
            'months' => $months,
            'highest_since' => $this->highestSince($months, $this->months($uncategorized, $today)),
        ];
    }

    private function everyAccountPredatesLastMonth(User $user, Carbon $today): bool
    {
        $lastMonth = $this->monthsAgo($today, 1)->toDateString();
        $firstDates = $user->transactions()
            ->withoutEstimates()
            ->toBase()
            ->groupBy('account_id')
            ->selectRaw('min(transaction_date) as first_date')
            ->pluck('first_date');

        return $firstDates->isNotEmpty()
            && $firstDates->every(fn (string $date): bool => substr($date, 0, 10) < $lastMonth);
    }

    /**
     * The six months, oldest first. Last month comes in two, so the same days
     * can be compared and the whole month still drawn. When this month is
     * further along than last month was long, its same days are all of it.
     *
     * @return array<string, PeriodComparator>
     */
    private function periods(Carbon $today): array
    {
        $periods = [];

        for ($ago = self::MONTHS - 1; $ago > 1; $ago--) {
            $month = $this->monthsAgo($today, $ago);
            $periods[$month->format('Y-m')] = new PeriodComparator($month, $month->copy()->endOfMonth());
        }

        $lastMonth = $this->monthsAgo($today, 1);
        $sameDay = $lastMonth->copy()->day(min($today->day, $lastMonth->daysInMonth));

        return [
            ...$periods,
            'last_same_days' => new PeriodComparator($lastMonth, $sameDay),
            'last_rest' => new PeriodComparator($sameDay->copy()->addDay(), $lastMonth->copy()->endOfMonth()),
            'current' => new PeriodComparator($this->monthsAgo($today, 0), $today),
        ];
    }

    /**
     * The clear rises by category id, the largest first and ties by id.
     *
     * @param  array<string, array<string, int>>  $spent
     * @return array<string, int>
     */
    private function clearRises(array $spent, int $uncategorizedBefore, string $currency): array
    {
        $before = array_map(fn (array $periods): int => max(0, $periods['last_same_days']), $spent);
        $floor = max(
            Money::toMinor(self::MIN_RISE_MAJOR_UNITS, $currency),
            array_sum($before) * self::MIN_SHARE_PERCENT / 100,
            $uncategorizedBefore + 1,
        );

        $rises = [];

        foreach ($spent as $categoryId => $periods) {
            $rise = $periods['current'] - $before[$categoryId];

            if ($before[$categoryId] > 0 && $rise >= $floor && $rise * 100 >= $before[$categoryId] * self::MIN_RISE_PERCENT) {
                $rises[$categoryId] = $rise;
            }
        }

        ksort($rises);
        arsort($rises);

        return $rises;
    }

    /**
     * @param  array<string, int>  $spent
     * @return list<array{month: string, amount: int}>
     */
    private function months(array $spent, Carbon $today): array
    {
        $byMonth = array_diff_key($spent, array_flip(['last_same_days', 'last_rest', 'current']));
        $byMonth[$this->monthsAgo($today, 1)->format('Y-m')] = $spent['last_same_days'] + $spent['last_rest'];
        $byMonth[$today->format('Y-m')] = $spent['current'];

        return array_map(
            fn (string $month, int $amount): array => ['month' => $month, 'amount' => $amount],
            array_keys($byMonth),
            array_values($byMonth),
        );
    }

    /**
     * The latest month that reached the current one's figure or, when none
     * did, the first of the six with any spending: every month after it was
     * lower. What a month left uncategorized counts as if it were all this
     * category's. Null when that is last month, which says nothing.
     *
     * @param  list<array{month: string, amount: int}>  $months
     * @param  list<array{month: string, amount: int}>  $uncategorized
     */
    private function highestSince(array $months, array $uncategorized): ?string
    {
        $current = array_pop($months);
        $lastMonth = end($months);
        $since = collect($months)->last(fn (array $month, int $index): bool => $current['amount'] <= $month['amount'] + $uncategorized[$index]['amount'])
            ?? collect($months)->first(fn (array $month): bool => $month['amount'] > 0);

        return $since === null || $since === $lastMonth ? null : $since['month'];
    }

    private function monthsAgo(Carbon $today, int $months): Carbon
    {
        return $today->copy()->startOfMonth()->subMonthsNoOverflow($months);
    }
}

<?php

namespace App\Services;

use App\Models\Transaction;
use Carbon\CarbonImmutable;
use Illuminate\Database\Eloquent\Builder;

/**
 * What every transaction a filter set matches adds up to: how many there are,
 * the total and average of the user's share of them in the reader's
 * currency, whether they are all expenses, all income or both, the same
 * filters month by month over the six months the filter ends in and, for a
 * date range, the same figures over the period of the same length just
 * before it.
 *
 * Built from SQL aggregates rather than the rows, so it is cheap enough for
 * every load of the transactions page and for counting a filter set before
 * it is applied.
 */
class TransactionFilterSummary
{
    /**
     * How many months the trend covers, the filter's last month included.
     */
    private const TREND_MONTHS = 6;

    public function __construct(private TransactionDayTotals $dayTotals) {}

    /**
     * The total adds up each day's figure, the user's share of each row
     * summed per currency and converted once at that day's rate as the day
     * headers do, so it agrees with them to the cent and with the analysis
     * drawer's total. Count and kind stay one per row, whatever its share.
     * A day with no rate leaves the total (and the average) null rather than
     * a figure that skipped it.
     *
     * @param  array<string, mixed>  $filters  As `IndexTransactionRequest::filters()` hands them, `user_id` included
     * @return array{count: int, total: ?int, average: ?int, kind: 'expense'|'income'|'mixed', currency: string, trend: list<array{month: string, total: ?int}>, previous: array{date_from: string, date_to: string, months: ?int, days: int, count: int, total: ?int, average: ?int}|null}
     */
    public function summarize(array $filters, string $currency): array
    {
        $figures = $this->figures($filters, $currency);

        return [
            'count' => $figures['count'],
            'total' => $figures['total'],
            'average' => $figures['average'],
            'kind' => $this->kind($figures['expenses_count'], $figures['incomes_count']),
            'currency' => $currency,
            'trend' => $this->trend($filters, $currency),
            'previous' => $this->previous($filters, $currency),
        ];
    }

    /**
     * The same figures over the period of the same length that ends the day
     * before the filter's starts, so the summary can say how it changed. A
     * range of whole calendar months steps back as many months (Sep–Nov is
     * compared with Jun–Aug); any other range steps back as many days. Only a
     * range with both ends has a length to compare.
     *
     * @param  array<string, mixed>  $filters
     * @return array{date_from: string, date_to: string, months: ?int, days: int, count: int, total: ?int, average: ?int}|null
     */
    private function previous(array $filters, string $currency): ?array
    {
        if (! isset($filters['date_from'], $filters['date_to'])) {
            return null;
        }

        $from = CarbonImmutable::parse($filters['date_from'])->startOfDay();
        $to = CarbonImmutable::parse($filters['date_to'])->startOfDay();

        if ($to->lessThan($from)) {
            return null;
        }

        $months = $this->wholeMonths($from, $to);
        $previousTo = $from->subDay();
        $previousFrom = $months === null
            ? $previousTo->subDays((int) $from->diffInDays($to))
            : $from->subMonthsNoOverflow($months);

        $figures = $this->figures([
            ...$filters,
            'date_from' => $previousFrom->toDateString(),
            'date_to' => $previousTo->toDateString(),
        ], $currency);

        return [
            'date_from' => $previousFrom->toDateString(),
            'date_to' => $previousTo->toDateString(),
            'months' => $months,
            'days' => (int) $previousFrom->diffInDays($previousTo) + 1,
            'count' => $figures['count'],
            'total' => $figures['total'],
            'average' => $figures['average'],
        ];
    }

    /**
     * How many calendar months the range covers when it starts on a month's
     * first day and ends on a month's last, or null when it does not.
     */
    private function wholeMonths(CarbonImmutable $from, CarbonImmutable $to): ?int
    {
        if ($from->day !== 1 || ! $to->isSameDay($to->endOfMonth())) {
            return null;
        }

        return ($to->year - $from->year) * 12 + $to->month - $from->month + 1;
    }

    /**
     * How many rows match, of each sign, and their total and average.
     *
     * @param  array<string, mixed>  $filters
     * @return array{count: int, expenses_count: int, incomes_count: int, total: ?int, average: ?int}
     */
    private function figures(array $filters, string $currency): array
    {
        $signs = $this->matching($filters)
            ->toBase()
            ->selectRaw('count(*) as transactions_count')
            ->selectRaw('sum(case when transactions.amount < 0 then 1 else 0 end) as expenses_count')
            ->selectRaw('sum(case when transactions.amount > 0 then 1 else 0 end) as incomes_count')
            ->first();

        $count = (int) $signs->transactions_count;
        $total = $count === 0 ? 0 : $this->sumOfDays($this->dayTotals->forEveryDay($this->matching($filters), $currency));

        return [
            'count' => $count,
            'expenses_count' => (int) $signs->expenses_count,
            'incomes_count' => (int) $signs->incomes_count,
            'total' => $total,
            'average' => $total === null || $count === 0 ? $total : (int) round($total / $count),
        ];
    }

    /**
     * Month by month over the window that ends in the filter's last month (or
     * this month without one), its own date range set aside for that window's.
     * A cashflow block is then read over the whole window, the period that
     * filter needs, rather than over the filter's own dates.
     *
     * @param  array<string, mixed>  $filters
     * @return list<array{month: string, total: ?int}>
     */
    private function trend(array $filters, string $currency): array
    {
        $end = isset($filters['date_to'])
            ? CarbonImmutable::parse($filters['date_to'])->endOfMonth()
            : CarbonImmutable::now()->endOfMonth();
        $start = $end->subMonthsNoOverflow(self::TREND_MONTHS - 1)->startOfMonth();

        $days = collect($this->dayTotals->forEveryDay($this->matching([
            ...$filters,
            'date_from' => $start->toDateString(),
            'date_to' => $end->toDateString(),
        ]), $currency));

        $trend = [];

        for ($month = $start; $month->lessThan($end); $month = $month->addMonthNoOverflow()) {
            $key = $month->format('Y-m');

            $trend[] = [
                'month' => $key,
                'total' => $this->sumOfDays($days->filter(fn (array $day, string $date): bool => str_starts_with($date, $key))->all()),
            ];
        }

        return $trend;
    }

    /**
     * @param  array<string, mixed>  $filters
     * @return Builder<Transaction>
     */
    private function matching(array $filters): Builder
    {
        return Transaction::query()
            ->where('user_id', $filters['user_id'])
            ->applyFilters($filters);
    }

    /**
     * @param  array<string, array{count: int, total: ?int}>  $days
     */
    private function sumOfDays(array $days): ?int
    {
        $total = 0;

        foreach ($days as $day) {
            if ($day['total'] === null) {
                return null;
            }

            $total += $day['total'];
        }

        return $total;
    }

    /**
     * @return 'expense'|'income'|'mixed'
     */
    private function kind(int $expenses, int $incomes): string
    {
        if ($expenses > 0 && $incomes === 0) {
            return 'expense';
        }

        if ($incomes > 0 && $expenses === 0) {
            return 'income';
        }

        return 'mixed';
    }
}

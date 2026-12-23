<?php

namespace App\Services;

use App\Models\Transaction;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Support\Collection;
use Illuminate\Support\Facades\DB;
use stdClass;

/**
 * How many transactions each day holds and what the user's share of them adds
 * up to, for the day headers of the transactions list.
 *
 * Each amount is weighed by the user's share of it, the transaction's own
 * share, else its account's, else all of it ({@see Transaction::OWNED_AMOUNT_SQL}),
 * as cash flow and the analysis drawer read it. The count stays one per row.
 *
 * Counted over every row the list's filters match, not over the page that was
 * served, so a day cut in two by the pagination shows its whole figure from
 * the first page on.
 */
class TransactionDayTotals
{
    public function __construct(private ExchangeRateService $exchangeRateService) {}

    /**
     * One grouped query over the given days. Each currency's sum is converted
     * at its own day's rate, the rate every row of that group would get, so it
     * matches converting row by row up to one rounding per currency instead of
     * one per row. A day holding an amount with no rate gets a null total: a
     * figure that skipped it would be wrong.
     *
     * A rate the table does not hold yet is fetched from the provider once and
     * stored, as every other conversion does; an unreachable provider answers
     * with no rate, so the day shows no total rather than holding up the page.
     *
     * @param  Builder<Transaction>  $filtered  The list's query with its filters, without order or eager loads
     * @param  Collection<int, string>  $dates  Days as `Y-m-d`
     * @return array<string, array{count: int, total: ?int}>
     */
    public function forDays(Builder $filtered, Collection $dates, string $currency): array
    {
        $dates = $dates->unique()->values();

        if ($dates->isEmpty()) {
            return [];
        }

        return $this->forEveryDay($filtered->whereIn('transactions.transaction_date', $dates->all()), $currency);
    }

    /**
     * The same figures for every day the query matches, as `forDays()` reads
     * them, for a summary that adds those days up rather than showing them.
     *
     * @param  Builder<Transaction>  $filtered  A query with its filters, without order or eager loads
     * @return array<string, array{count: int, total: ?int}>
     */
    public function forEveryDay(Builder $filtered, string $currency): array
    {
        $groups = $this->joinAccountShares($filtered)
            ->toBase()
            ->select('transactions.transaction_date', 'transactions.currency_code')
            ->selectRaw('count(*) as transactions_count, sum('.Transaction::OWNED_AMOUNT_SQL.') as amount_sum')
            ->groupBy('transactions.transaction_date', 'transactions.currency_code')
            ->get();

        // Only days holding another currency need a rate, so a reader who
        // keeps everything in one currency never reads the rates table here.
        $this->exchangeRateService->preloadRates($currency, $groups
            ->reject(fn (stdClass $group): bool => strcasecmp($group->currency_code, $currency) === 0)
            ->map(fn (stdClass $group): string => $this->dayOf($group)));

        return $groups
            ->groupBy(fn (stdClass $group): string => $this->dayOf($group))
            ->map(fn (Collection $day, string $date): array => [
                'count' => (int) $day->sum('transactions_count'),
                'total' => $this->convertedTotal($day, $currency, $date),
            ])
            ->all();
    }

    /**
     * Join each row's account share under the name {@see Transaction::OWNED_AMOUNT_SQL}
     * reads it by. The filters leave columns like `user_id` and `currency_code`
     * unqualified, which a join of the whole accounts table would make
     * ambiguous, so only the two columns the share needs are joined. Like
     * {@see Transaction::scopeJoinOwningAccount()}, it ignores the account's
     * soft-delete scope, so the rows are exactly the ones the list shows.
     * Joined on a copy, so the caller's query is left as it was handed in.
     *
     * @param  Builder<Transaction>  $filtered
     * @return Builder<Transaction>
     */
    private function joinAccountShares(Builder $filtered): Builder
    {
        return (clone $filtered)->joinSub(
            DB::table('accounts')->select('id', 'ownership_percentage'),
            'accounts',
            'accounts.id',
            '=',
            'transactions.account_id',
        );
    }

    /**
     * @param  Collection<int, stdClass>  $day
     */
    private function convertedTotal(Collection $day, string $currency, string $date): ?int
    {
        $total = 0;

        foreach ($day as $group) {
            $converted = $this->exchangeRateService->convertOrNull($group->currency_code, $currency, (int) $group->amount_sum, $date);

            if ($converted === null) {
                return null;
            }

            $total += $converted;
        }

        return $total;
    }

    /**
     * The group's day as `Y-m-d`, whichever way the driver hands the DATE back.
     */
    private function dayOf(stdClass $group): string
    {
        return substr((string) $group->transaction_date, 0, 10);
    }
}

<?php

namespace App\Services\Forecast;

use App\Models\Transaction;
use App\Models\User;
use App\Services\Forecast\Data\RecurringCharge;

/**
 * What one recurring charge has cost over the last 12 months, the month in
 * progress included: what it took each calendar month (empty months
 * included), plus every transaction it was detected from, newest first,
 * and the last of them. The list reaches past the window so a yearly
 * charge, last paid a year ago, still shows its payments. Only the
 * transactions the detector linked to the charge count, so a payment it
 * did not match is left out. Amounts are what went
 * out, positive: a refund linked to the charge takes off what it gave back.
 *
 * The average is over the months since the charge first shows up in the
 * window, the month in progress included, so a charge that started three
 * months ago is not diluted by the nine empty months before it.
 */
class RecurringChargeHistory
{
    private const MONTHS = 12;

    /**
     * @return array{months: list<array{month: string, amount: int, count: int}>, transactions: list<array{id: string, date: string, description: string, accountName: string|null, categoryName: string|null, amount: int, currencyCode: string}>, lastCharge: int|null, total: int, average: int}
     */
    public function of(User $user, RecurringCharge $charge): array
    {
        $today = $user->localToday()->toDateString();
        $from = ForecastCalendar::monthStart($today, -(self::MONTHS - 1));

        $transactions = Transaction::query()
            ->where('user_id', $user->id)
            ->whereKey($charge->transactionIds)
            ->where('transaction_date', '<=', $today)
            ->with(['account:id,name', 'category:id,name'])
            ->orderByDesc('transaction_date')
            ->orderByDesc('id')
            ->get();

        $months = $this->months($from, $transactions->all());
        $total = array_sum(array_column($months, 'amount'));
        $firstChargedMonth = collect($months)->search(fn (array $month): bool => $month['count'] > 0);
        $last = $transactions->first();

        return [
            'months' => $months,
            'transactions' => $transactions->map(fn (Transaction $transaction): array => $this->transactionOf($transaction))->values()->all(),
            'lastCharge' => $last === null ? null : -$last->amount,
            'total' => $total,
            'average' => $firstChargedMonth === false ? 0 : (int) round($total / (self::MONTHS - $firstChargedMonth)),
        ];
    }

    /**
     * @return array{id: string, date: string, description: string, accountName: string|null, categoryName: string|null, amount: int, currencyCode: string}
     */
    private function transactionOf(Transaction $transaction): array
    {
        return [
            'id' => $transaction->id,
            'date' => $transaction->transaction_date->toDateString(),
            'description' => (string) $transaction->description,
            'accountName' => $transaction->account?->name,
            'categoryName' => $transaction->category?->name,
            'amount' => $transaction->amount,
            'currencyCode' => $transaction->currency_code,
        ];
    }

    /**
     * Each calendar month of the window, oldest first, with what the charge
     * took in it (what went out, minor units) and how many times; a
     * transaction before the window counts in none.
     *
     * @param  list<Transaction>  $transactions
     * @return list<array{month: string, amount: int, count: int}>
     */
    private function months(string $from, array $transactions): array
    {
        $months = [];

        for ($offset = 0; $offset < self::MONTHS; $offset++) {
            $month = substr(ForecastCalendar::monthStart($from, $offset), 0, 7);
            $months[$month] = ['month' => $month, 'amount' => 0, 'count' => 0];
        }

        foreach ($transactions as $transaction) {
            $month = $transaction->transaction_date->format('Y-m');

            if (! isset($months[$month])) {
                continue;
            }

            $months[$month]['amount'] -= $transaction->amount;
            $months[$month]['count']++;
        }

        return array_values($months);
    }
}

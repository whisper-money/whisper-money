<?php

namespace App\Services\Forecast;

use App\Models\Account;
use App\Models\ForecastRecurringKind;
use App\Models\User;
use App\Services\Forecast\Data\RecurringCharge;

/**
 * The Transactions page's "Recurring charges" panel of one space: each
 * recurring charge (see RecurringCharges) with its account, and what they
 * all cost a month and a year, per currency. The transactions each charge
 * was detected from mark its rows, and `unreviewedCount` (the charges not
 * classified yet) is what its header button counts.
 *
 * A charge's `kind` (`subscription` or `fixed`) is the one the user moved it
 * to (see ForecastRecurringKindController) or, for Pro users with AI
 * consent, the one the AI gave it (`kindSource` says which); null until
 * either does. `kindSource` is null for a charge nobody looked at yet, which
 * is what sends the AI to classify it (see ClassifyRecurringChargesJob).
 */
class RecurringChargesPresenter
{
    public function __construct(private readonly RecurringCharges $charges) {}

    /**
     * @return array{charges: list<array<string, mixed>>, totals: list<array{currencyCode: string, monthly: int, yearly: int}>, unreviewedCount: int}
     */
    public function present(User $user, string $spaceId): array
    {
        $charges = $this->charges->for($user, $spaceId);
        $accounts = Account::query()->whereKey(array_unique(array_map(fn (RecurringCharge $charge): string => $charge->accountId, $charges)))->pluck('name', 'id');
        $kinds = ForecastRecurringKind::query()->where('user_id', $user->id)->forSpace($spaceId)->get()->keyBy('charge_key');
        $presented = array_map(fn (RecurringCharge $charge): array => $this->chargeOf($charge, $accounts->get($charge->accountId), $kinds->get($charge->key)), $charges);

        return [
            'charges' => $presented,
            'totals' => $this->totals($charges),
            'unreviewedCount' => count(array_filter($presented, fn (array $charge): bool => $charge['kind'] === null)),
        ];
    }

    /**
     * @return array<string, mixed>
     */
    private function chargeOf(RecurringCharge $charge, ?string $accountName, ?ForecastRecurringKind $kind): array
    {
        return [
            'key' => $charge->key,
            'name' => $charge->name,
            'accountId' => $charge->accountId,
            'accountName' => $accountName,
            'currencyCode' => $charge->currencyCode,
            'frequency' => $charge->frequency->value,
            'amount' => $charge->amount,
            'monthly' => $charge->monthly,
            'yearly' => $charge->yearly,
            'lastChargedOn' => $charge->lastChargedOn,
            'nextChargeOn' => $charge->nextChargeOn,
            'transactionIds' => $charge->transactionIds,
            'kind' => $kind?->kind?->value,
            'kindSource' => $kind?->source->value,
        ];
    }

    /**
     * What the charges cost a month and a year, per currency.
     *
     * @param  list<RecurringCharge>  $charges
     * @return list<array{currencyCode: string, monthly: int, yearly: int}>
     */
    private function totals(array $charges): array
    {
        $totals = [];

        foreach ($charges as $charge) {
            $totals[$charge->currencyCode] ??= ['currencyCode' => $charge->currencyCode, 'monthly' => 0, 'yearly' => 0];
            $totals[$charge->currencyCode]['monthly'] += $charge->monthly;
            $totals[$charge->currencyCode]['yearly'] += $charge->yearly;
        }

        return array_values($totals);
    }
}

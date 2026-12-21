<?php

namespace App\Services\Forecast;

use App\Enums\RecurringChargeKind;
use App\Models\Account;
use App\Models\ForecastRecurringKind;
use App\Models\ForecastRecurringView;
use App\Models\User;
use App\Services\Forecast\Data\RecurringCharge;
use Illuminate\Support\Collection;

/**
 * The Transactions page's "Recurring charges" panel of one space: each
 * recurring charge (see RecurringCharges) with its account, and what they
 * all cost a month and a year, per currency. The transactions each charge
 * was detected from mark its rows, and `unreviewedCount` is what its header
 * button counts: the charges not classified yet or new to the user, each
 * once. A charge is new (`isNew`) until the user opens the panel with it in
 * it (see ForecastRecurringViewController).
 *
 * A charge's `kind` (`subscription` or `fixed`) is the one the user moved it
 * to (see ForecastRecurringKindController) or, for Pro users with AI
 * consent, the one the AI gave it (`kindSource` says which); null until
 * either does. `kindSource` is null for a charge nobody looked at yet, which
 * is what sends the AI to classify it (see ClassifyRecurringChargesJob).
 * The charges can be up to three days old (see RecurringCharges), so the
 * ones of an account deleted since are left out. The ones the user said are
 * not recurring are left out of the list, the totals, the count and the rows'
 * marks, and listed apart in `dismissed`, so they can be restored.
 */
class RecurringChargesPresenter
{
    public function __construct(private readonly RecurringCharges $charges) {}

    /**
     * @return array{charges: list<array<string, mixed>>, totals: list<array{currencyCode: string, monthly: int, yearly: int}>, unreviewedCount: int, dismissed: list<array<string, mixed>>}
     */
    public function present(User $user, string $spaceId): array
    {
        $all = $this->charges->for($user, $spaceId);
        $accounts = Account::query()->whereKey(array_unique(array_map(fn (RecurringCharge $charge): string => $charge->accountId, $all)))->pluck('name', 'id');
        $kinds = ForecastRecurringKind::query()->where('user_id', $user->id)->forSpace($spaceId)->get()->keyBy('charge_key');
        [$dismissed, $charges] = collect($all)
            ->filter(fn (RecurringCharge $charge): bool => $accounts->has($charge->accountId))
            ->partition(fn (RecurringCharge $charge): bool => $kinds->get($charge->key)?->kind === RecurringChargeKind::NotRecurring)
            ->map(fn (Collection $charges): array => $charges->values()->all());
        $seen = $this->seenKeys($user, $spaceId, $charges);
        $presented = array_map(fn (RecurringCharge $charge): array => $this->chargeOf($charge, $accounts->get($charge->accountId), $kinds->get($charge->key), ! isset($seen[$charge->key])), $charges);

        return [
            'charges' => $presented,
            'totals' => $this->totals($charges),
            'dismissed' => array_map(fn (RecurringCharge $charge): array => $this->dismissedOf($charge, $accounts->get($charge->accountId)), $dismissed),
            'unreviewedCount' => count(array_filter($presented, fn (array $charge): bool => $charge['kind'] === null || $charge['isNew'])),
        ];
    }

    /**
     * @return array<string, mixed>
     */
    private function chargeOf(RecurringCharge $charge, ?string $accountName, ?ForecastRecurringKind $kind, bool $isNew): array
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
            'isNew' => $isNew,
        ];
    }

    /**
     * @return array{key: string, name: string, accountName: ?string, currencyCode: string, frequency: string, amount: int}
     */
    private function dismissedOf(RecurringCharge $charge, ?string $accountName): array
    {
        return [
            'key' => $charge->key,
            'name' => $charge->name,
            'accountName' => $accountName,
            'currencyCode' => $charge->currencyCode,
            'frequency' => $charge->frequency->value,
            'amount' => $charge->amount,
        ];
    }

    /**
     * The keys of `$charges` the user has seen in the space, as array keys.
     *
     * @param  list<RecurringCharge>  $charges
     * @return array<string, int>
     */
    private function seenKeys(User $user, string $spaceId, array $charges): array
    {
        if ($charges === []) {
            return [];
        }

        return ForecastRecurringView::query()
            ->where('user_id', $user->id)
            ->forSpace($spaceId)
            ->whereIn('charge_key', array_map(fn (RecurringCharge $charge): string => $charge->key, $charges))
            ->pluck('charge_key')
            ->flip()
            ->all();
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

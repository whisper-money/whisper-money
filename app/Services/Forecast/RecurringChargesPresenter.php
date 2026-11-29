<?php

namespace App\Services\Forecast;

use App\Enums\ForecastSuggestionKind;
use App\Enums\RecurringChargeKind;
use App\Models\Account;
use App\Models\ForecastDismissal;
use App\Models\ForecastRecurringDrop;
use App\Models\ForecastRecurringKind;
use App\Models\User;
use App\Services\Forecast\Data\RecurringCharge;

/**
 * The "Recurring transactions" card of one space: each recurring charge
 * (see RecurringCharges) with its account, whether the user is dropping it
 * (from which month, and how much that took off the forecast, which is
 * less than the charge when its category had less left) or keeping it,
 * and what they all cost a month and a year, per currency. Dropped and kept
 * charges stay listed. The Transactions page's "Recurring charges" panel
 * reads the same payload: the transactions each charge was detected from
 * mark its rows, and `unreviewedCount` (charges neither kept nor dropped)
 * is what its header button counts.
 *
 * A charge's `kind` is the one the user moved it to (see
 * ForecastRecurringKindController); until they do, `subscription` when it
 * can be dropped (no category, or an expense one: spend the user could
 * cancel) and `fixed` otherwise.
 */
class RecurringChargesPresenter
{
    public function __construct(
        private readonly RecurringCharges $charges,
        private readonly RecurringChargeDrops $drops,
    ) {}

    /**
     * @return array{charges: list<array<string, mixed>>, totals: list<array{currencyCode: string, monthly: int, yearly: int}>, unreviewedCount: int}
     */
    public function present(User $user, string $spaceId): array
    {
        $charges = $this->charges->for($user, $spaceId);
        $accounts = Account::query()->whereKey(array_unique(array_map(fn (RecurringCharge $charge): string => $charge->accountId, $charges)))->pluck('name', 'id');
        $expenseCategoryIds = $this->drops->expenseCategoryIds($user);
        $drops = ForecastRecurringDrop::query()->where('user_id', $user->id)->forSpace($spaceId)->with('adjustment')->get()->keyBy('charge_key');
        $kept = ForecastDismissal::query()->where('user_id', $user->id)->forSpace($spaceId)->where('kind', ForecastSuggestionKind::Kept)->pluck('fingerprint')->flip();
        $kinds = ForecastRecurringKind::query()->where('user_id', $user->id)->forSpace($spaceId)->pluck('kind', 'charge_key');
        $presented = array_map(function (RecurringCharge $charge) use ($accounts, $expenseCategoryIds, $drops, $kept, $kinds): array {
            $canDrop = $this->drops->canDrop($charge, $expenseCategoryIds);
            $kind = $kinds->get($charge->key) ?? ($canDrop ? RecurringChargeKind::Subscription : RecurringChargeKind::Fixed);

            return $this->chargeOf($charge, $accounts->get($charge->accountId), $canDrop, $kind, $drops->get($charge->key), $kept->has($charge->key));
        }, $charges);

        return [
            'charges' => $presented,
            'totals' => $this->totals($charges),
            'unreviewedCount' => count(array_filter($presented, fn (array $charge): bool => $charge['drop'] === null && ! $charge['kept'])),
        ];
    }

    /**
     * @return array<string, mixed>
     */
    private function chargeOf(RecurringCharge $charge, ?string $accountName, bool $canDrop, RecurringChargeKind $kind, ?ForecastRecurringDrop $drop, bool $kept): array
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
            'canDrop' => $canDrop,
            'kind' => $kind->value,
            'drop' => $this->dropOf($drop),
            'kept' => $kept,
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

    /**
     * @return array{id: string, month: string, reduction: int}|null
     */
    private function dropOf(?ForecastRecurringDrop $drop): ?array
    {
        if ($drop === null) {
            return null;
        }

        return [
            'id' => $drop->id,
            'month' => ForecastCalendar::monthKey($drop->adjustment->starts_on->toDateString()),
            'reduction' => $drop->reduction,
        ];
    }
}

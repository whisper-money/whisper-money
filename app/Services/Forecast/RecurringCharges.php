<?php

namespace App\Services\Forecast;

use App\Enums\ForecastSuggestionKind;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Forecast\Data\ForecastCandidate;
use App\Services\Forecast\Data\RecurringCharge;
use Illuminate\Support\Collection;
use Illuminate\Support\Facades\Cache;

/**
 * What the user pays again and again in one space: RecurringDetector run
 * live over the last 25 months of the accounts the forecast includes, plus
 * the yearly charges AnnualSuggester proves from two charges, keeping only
 * the outgoing charges that are not transfers between the user's accounts.
 * 25 months always holds the two last charges of a yearly payment that is
 * still going; three need a longer history, which few users have. Each
 * one costs the median of its last three charges; the most expensive a
 * month comes first. It never touches the projection.
 *
 * Working them out reads 25 months of history, and the Transactions page,
 * a charge's detail and the AI classifier all ask, so what was worked out
 * for today is kept per user and space for three days, as plain arrays:
 * the cache store refuses to unserialize objects. Charges that started or
 * stopped since, and `nextChargeOn`, may be up to three days old; what the
 * user decides on top of them (kinds, "seen") is read live by the callers.
 * Only changing which accounts the forecast includes, and "Start over",
 * forget it; new transactions and bank syncs do not. A caller passing its
 * own `$today` always gets a fresh run, never the cached one. Finding no
 * charge is not kept: it is cheap, and it is what a user who has not
 * connected their bank yet gets, who should not wait three days to see them.
 */
class RecurringCharges
{
    private const HISTORY_MONTHS = 25;

    private const AMOUNT_CHARGES = 3;

    private const TTL_DAYS = 3;

    public function __construct(
        private readonly ForecastHistory $history,
        private readonly RecurringDetector $detector,
        private readonly AnnualSuggester $annual,
        private readonly TransferPairer $pairer,
        private readonly DescriptionFingerprint $fingerprint,
        private readonly ForecastAccounts $accounts,
    ) {}

    /**
     * @return list<RecurringCharge>
     */
    public function for(User $user, string $spaceId, ?string $today = null): array
    {
        if ($today !== null) {
            return $this->detect($user, $spaceId, $today);
        }

        $cached = Cache::get($this->key($user, $spaceId));

        if (is_array($cached)) {
            return array_map(fn (array $charge): RecurringCharge => RecurringCharge::fromArray($charge), $cached);
        }

        $charges = $this->detect($user, $spaceId, $user->localToday()->toDateString());

        if ($charges !== []) {
            Cache::put($this->key($user, $spaceId), array_map(fn (RecurringCharge $charge): array => $charge->toArray(), $charges), now()->addDays(self::TTL_DAYS));
        }

        return $charges;
    }

    /**
     * Drops the kept charges of the space, so the next ask works them out again.
     */
    public function forget(User $user, string $spaceId): void
    {
        Cache::forget($this->key($user, $spaceId));
    }

    /**
     * @return list<RecurringCharge>
     */
    private function detect(User $user, string $spaceId, string $today): array
    {
        $accountIds = $this->accounts->included($user, $spaceId)->modelKeys();
        $transactions = $this->history->transactions($user, $spaceId, ForecastCalendar::monthStart($today, -self::HISTORY_MONTHS), $today, $accountIds);
        $groups = $this->fingerprint->groups($transactions);
        $legs = $this->pairer->pair($transactions);
        $candidates = [...$this->detector->detect($groups, $legs, $today), ...$this->annual->suggest($groups, $legs, $today)];
        $byId = $transactions->keyBy('id');
        $parents = $this->history->parentCategories($user);

        $charges = array_map(
            fn (ForecastCandidate $candidate): RecurringCharge => $this->chargeOf($candidate, $byId, $parents),
            array_values(array_filter($candidates, fn (ForecastCandidate $candidate): bool => $candidate->amount < 0 && $candidate->kind !== ForecastSuggestionKind::Transfer)),
        );

        usort($charges, fn (RecurringCharge $a, RecurringCharge $b): int => [$b->monthly, $a->name] <=> [$a->monthly, $b->name]);

        return $charges;
    }

    /**
     * The charge with `$key`, if the user still pays it in the space.
     */
    public function find(User $user, string $spaceId, string $key): ?RecurringCharge
    {
        foreach ($this->for($user, $spaceId) as $charge) {
            if ($charge->key === $key) {
                return $charge;
            }
        }

        return null;
    }

    private function key(User $user, string $spaceId): string
    {
        // "v1": bump it when RecurringCharge's fields change, so arrays kept in the old shape are never read back.
        return "forecast:recurring-charges:v1:{$user->id}:{$spaceId}";
    }

    /**
     * @param  Collection<string, Transaction>  $byId
     * @param  array<string, string>  $parents
     */
    private function chargeOf(ForecastCandidate $candidate, Collection $byId, array $parents): RecurringCharge
    {
        $recent = array_slice($candidate->transactionIds, -self::AMOUNT_CHARGES);
        $amount = (int) round(collect($recent)->map(fn (string $id): int => abs((int) $byId->get($id)?->amount))->median());
        $yearly = $amount * (int) $candidate->frequency->perYear();

        return new RecurringCharge(
            key: RecurringCharge::keyOf($candidate->accountId, $candidate->identity()),
            name: $candidate->name,
            accountId: $candidate->accountId,
            currencyCode: $candidate->currencyCode,
            categoryId: $candidate->categoryId === null ? null : ($parents[$candidate->categoryId] ?? null),
            frequency: $candidate->frequency,
            amount: $amount,
            monthly: (int) round($yearly / 12),
            yearly: $yearly,
            lastChargedOn: $candidate->lastChargedOn,
            nextChargeOn: $candidate->nextDate,
            transactionIds: $candidate->transactionIds,
        );
    }
}

<?php

namespace App\Services\Forecast;

use App\Enums\RecurringChargeKind;
use App\Models\ForecastDismissal;
use App\Models\ForecastItem;
use App\Models\ForecastRecurringKind;
use App\Models\User;
use App\Services\Forecast\Data\ForecastCandidate;
use App\Services\Forecast\Data\RecurringCharge;

/**
 * The yearly payments the forecast proposes to a user in one space, for the
 * second step of the review, read from the last 18 months of the accounts
 * the forecast includes. A suggestion the user dismissed, or one an
 * existing line of the same account already covers by fingerprint, is not
 * proposed again, nor one the user said is not a recurring charge (see
 * ForecastRecurringKind). Nothing is stored.
 */
class ForecastSuggestions
{
    private const HISTORY_MONTHS = 18;

    public function __construct(
        private readonly ForecastHistory $history,
        private readonly AnnualSuggester $annual,
        private readonly TransferPairer $pairer,
        private readonly DescriptionFingerprint $fingerprint,
        private readonly ForecastAccounts $accounts,
    ) {}

    /**
     * @return list<ForecastCandidate>
     */
    public function for(User $user, string $spaceId, ?string $today = null): array
    {
        $today ??= $user->localToday()->toDateString();
        $accountIds = $this->accounts->included($user, $spaceId)->modelKeys();
        $transactions = $this->history->transactions($user, $spaceId, ForecastCalendar::monthStart($today, -self::HISTORY_MONTHS), $today, $accountIds);
        $legs = $this->pairer->pair($transactions);
        $groups = $this->fingerprint->groups($transactions);
        $known = $this->knownKeys($user, $spaceId);

        $isNew = fn (ForecastCandidate $candidate): bool => ! isset($known['dismissed'][$candidate->kind->value.'|'.$candidate->identity()])
            && ! isset($known['planned'][$candidate->accountId.'|'.$candidate->identity()])
            && ! isset($known['notRecurring'][RecurringCharge::keyOf($candidate->accountId, $candidate->identity())]);

        return array_values(array_filter($this->annual->suggest($groups, $legs, $today), $isNew));
    }

    /**
     * @return array{dismissed: array<string, true>, planned: array<string, true>, notRecurring: array<string, true>}
     */
    private function knownKeys(User $user, string $spaceId): array
    {
        $dismissed = ForecastDismissal::query()
            ->where('user_id', $user->id)
            ->forSpace($spaceId)
            ->get(['kind', 'fingerprint'])
            ->map(fn (ForecastDismissal $dismissal): string => $dismissal->kind->value.'|'.$dismissal->fingerprint);

        $planned = ForecastItem::query()
            ->where('user_id', $user->id)
            ->forSpace($spaceId)
            ->notArchived()
            ->whereNotNull('fingerprint')
            ->get(['account_id', 'fingerprint'])
            ->map(fn (ForecastItem $item): string => $item->account_id.'|'.$item->fingerprint);

        $notRecurring = ForecastRecurringKind::query()
            ->where('user_id', $user->id)
            ->forSpace($spaceId)
            ->where('kind', RecurringChargeKind::NotRecurring)
            ->pluck('charge_key');

        return [
            'dismissed' => array_fill_keys($dismissed->all(), true),
            'planned' => array_fill_keys($planned->all(), true),
            'notRecurring' => array_fill_keys($notRecurring->all(), true),
        ];
    }
}

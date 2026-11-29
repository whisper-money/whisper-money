<?php

namespace App\Jobs;

use App\Models\User;
use App\Services\Ai\AiCategorizationGate;
use App\Services\Ai\RecurringChargeKindClassifier;
use Illuminate\Contracts\Queue\ShouldBeUnique;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Foundation\Queue\Queueable;

/**
 * Has the AI tell subscriptions from fixed costs among the recurring
 * charges of a space nobody classified yet (RecurringChargeKindClassifier).
 * Dispatched when the Transactions page sends its "Recurring charges" panel
 * with such a charge in it; the next visit shows the result.
 */
class ClassifyRecurringChargesJob implements ShouldBeUnique, ShouldQueue
{
    use Queueable;

    public int $timeout = 120;

    /**
     * A retry re-bills Jev for the charges it already answered: never.
     */
    public int $tries = 1;

    /**
     * Safety TTL for the unique lock in case a worker dies mid-run.
     */
    public int $uniqueFor = 600;

    public function __construct(public User $user, public string $spaceId) {}

    public function uniqueId(): string
    {
        return "{$this->user->id}:{$this->spaceId}";
    }

    public function viaQueue(): string
    {
        return (string) config('ai_categorization.queue');
    }

    /**
     * Re-checked at run time: the plan or the AI consent may have lapsed
     * while the job waited.
     */
    public function handle(AiCategorizationGate $gate, RecurringChargeKindClassifier $classifier): void
    {
        if (! $gate->allows($this->user)) {
            return;
        }

        $classifier->classify($this->user, $this->spaceId);
    }
}

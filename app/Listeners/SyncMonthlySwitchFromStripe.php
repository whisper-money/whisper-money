<?php

namespace App\Listeners;

use App\Models\Subscription;
use Laravel\Cashier\Events\WebhookHandled;
use Stripe\Exception\ApiErrorException;

/**
 * Forgets a switch to monthly (`subscriptions.switches_to_monthly_at`) once the
 * subscription schedule carrying it is gone: released after its first monthly
 * month as planned, released or cancelled in Stripe's dashboard, or the
 * subscription ended. Until then the app keeps releasing it before any change
 * Stripe would refuse (`ReleaseMonthlySwitch`).
 *
 * Stripe does not deliver events in order, and one sent before the schedule
 * was attached carries no schedule either, so the schedule is read from the
 * subscription as Stripe has it now.
 */
class SyncMonthlySwitchFromStripe
{
    public function handle(WebhookHandled $event): void
    {
        $type = $event->payload['type'] ?? null;

        if (! in_array($type, ['customer.subscription.updated', 'customer.subscription.deleted'], true)) {
            return;
        }

        $object = $event->payload['data']['object'] ?? [];
        $stripeId = $object['id'] ?? null;
        $subscription = is_string($stripeId) && $stripeId !== ''
            ? Subscription::query()->where('stripe_id', $stripeId)->first()
            : null;

        if ($subscription?->switches_to_monthly_at === null || ! empty($object['schedule'])) {
            return;
        }

        if ($type === 'customer.subscription.updated' && $this->stillScheduled($subscription)) {
            return;
        }

        $subscription->forceFill(['switches_to_monthly_at' => null])->save();
    }

    /**
     * Whether Stripe still has a schedule on it. Left as it is rather than
     * guessed when Stripe cannot say: the next event syncs it.
     */
    private function stillScheduled(Subscription $subscription): bool
    {
        if ($subscription->owner->cannotUseStripe()) {
            return true;
        }

        try {
            return ! empty($subscription->asStripeSubscription()->schedule);
        } catch (ApiErrorException $exception) {
            report($exception);

            return true;
        }
    }
}

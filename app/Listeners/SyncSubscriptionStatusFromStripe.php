<?php

namespace App\Listeners;

use App\Models\FailedInvoice;
use App\Models\Subscription;
use Laravel\Cashier\Events\WebhookHandled;
use Stripe\Exception\ApiErrorException;

/**
 * Puts back the status of a subscription with a failed invoice open, as
 * Stripe has it now, after Cashier wrote the one in the event.
 *
 * Cashier copies the `status` of every `customer.subscription.updated` it
 * receives, in the order they arrive, and Stripe does not deliver events in
 * order: an update sent before a renewal failed (the trial ending, the new
 * period starting) landing after the one that moved it to `past_due` sets it
 * back to `active`. The payment banner and the dunning emails read that copy,
 * so it is re-read from Stripe, only while an invoice is still being chased:
 * the rest of the time the status Cashier writes is the one that matters.
 */
class SyncSubscriptionStatusFromStripe
{
    public function handle(WebhookHandled $event): void
    {
        if (($event->payload['type'] ?? null) !== 'customer.subscription.updated') {
            return;
        }

        $stripeId = $event->payload['data']['object']['id'] ?? null;

        if (! is_string($stripeId) || ! FailedInvoice::query()->open()->where('stripe_subscription_id', $stripeId)->exists()) {
            return;
        }

        $subscription = Subscription::query()->where('stripe_id', $stripeId)->first();

        if ($subscription === null || $subscription->owner->cannotUseStripe()) {
            return;
        }

        try {
            $status = $subscription->asStripeSubscription()->status;
        } catch (ApiErrorException $exception) {
            // Left as Cashier wrote it: the next event, or the dunning email's
            // own check, gets another chance.
            report($exception);

            return;
        }

        $subscription->forceFill(['stripe_status' => $status]);

        if ($subscription->isDirty()) {
            $subscription->save();
        }
    }
}

<?php

namespace App\Listeners;

use App\Models\FailedInvoice;
use App\Models\Subscription;
use Laravel\Cashier\Events\WebhookHandled;
use Stripe\Exception\ApiErrorException;

/**
 * Puts back the status of a subscription with a failed invoice open, as
 * Stripe has it now, after Cashier wrote the one in the event (see
 * {@see Subscription::syncBillingStatusFromStripe()}). The payment banner and
 * the dunning emails read that copy, so it is re-read only while an invoice is
 * still being chased: the rest of the time the status Cashier writes is the
 * one that matters.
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
            $subscription->syncBillingStatusFromStripe();
        } catch (ApiErrorException $exception) {
            // Left as Cashier wrote it: the next event, or the dunning email's
            // own check, gets another chance.
            report($exception);
        }
    }
}

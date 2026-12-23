<?php

namespace App\Actions\Subscription;

use App\Models\Subscription;
use Stripe\Exception\ApiErrorException;

/**
 * Takes off the subscription schedule a switch to monthly put on a
 * subscription (`ScheduleSwitchToMonthly`), so the subscription can be changed
 * directly again: Stripe refuses to set a cancellation on a subscription a
 * schedule manages. Releasing keeps the subscription exactly as it is now and
 * drops the phases still to come.
 *
 * The schedule stays attached through the first monthly month too (it
 * releases itself after it), so this runs for any switch on record, past or
 * still to come.
 */
class ReleaseMonthlySwitch
{
    /**
     * @throws ApiErrorException
     */
    public function handle(Subscription $subscription): void
    {
        if ($subscription->switches_to_monthly_at === null) {
            return;
        }

        $schedule = $subscription->asStripeSubscription()->schedule;
        $scheduleId = is_string($schedule) ? $schedule : $schedule?->id;

        if ($scheduleId !== null) {
            $subscription->owner->stripe()->subscriptionSchedules->release($scheduleId);
        }

        $subscription->forceFill(['switches_to_monthly_at' => null])->save();
    }
}

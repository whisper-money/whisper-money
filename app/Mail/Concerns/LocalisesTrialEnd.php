<?php

namespace App\Mail\Concerns;

use App\Models\User;
use Carbon\CarbonImmutable;

/**
 * The trial end date as the reader's calendar has it.
 *
 * Stripe reports the trial end in UTC, which can land on the previous or next
 * day for the reader. A user with no usable timezone reads it in the app's.
 *
 * @property User $user
 * @property CarbonImmutable $trialEndsAt
 */
trait LocalisesTrialEnd
{
    private function localTrialEnd(): CarbonImmutable
    {
        return $this->trialEndsAt->setTimezone($this->user->localTimezone());
    }
}

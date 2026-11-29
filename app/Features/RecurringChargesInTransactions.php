<?php

namespace App\Features;

use App\Models\User;
use Laravel\Pennant\Feature;

/**
 * Gates the "Recurring charges" panel on the Transactions page: a header
 * button counting the charges the user has not reviewed yet, the panel that
 * lists them, and a mark on the rows that make each one up. Off for everyone
 * until activated per user.
 *
 * It works on its own, without the Forecast flag: the charges are the ones
 * the forecast's recurring detector finds over the accounts the forecast
 * includes (the defaults by account type when the user never set them), and
 * keeping, dropping or classifying one goes through the recurring-charges
 * endpoints, which either flag opens. A drop still writes the forecast's
 * estimate adjustment, which only shows once the Forecast flag is on.
 *
 * Guests never see it, so they read it as off without a lookup.
 *
 * @api
 */
class RecurringChargesInTransactions
{
    /**
     * Resolve the feature's initial value.
     */
    public function resolve(?User $user): bool
    {
        return false;
    }

    /**
     * Whether the user gets the panel. The shared
     * `features.recurringInTransactions` and the Transactions page's
     * `recurringCharges` prop both read it, so they never disagree.
     */
    public static function activeFor(User $user): bool
    {
        return Feature::for($user)->active(self::class);
    }
}

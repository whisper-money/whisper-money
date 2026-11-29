<?php

namespace App\Features;

use App\Models\User;

/**
 * Gates the "Recurring charges" panel on the Transactions page: a header
 * button counting the charges the user has not reviewed yet, the panel that
 * lists them, and a mark on the rows that make each one up. Off for everyone
 * until activated per user.
 *
 * It only takes effect alongside the Forecast flag: the charges are the ones
 * the forecast detects over the accounts it includes, and keeping or dropping
 * one goes through the forecast's endpoints, which that flag guards. With
 * either off, the Transactions page does not change.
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
}

<?php

namespace App\Features;

use App\Models\User;

/**
 * Gates "My share" per transaction: setting the user's share of a single
 * transaction, overriding the share of its account for that row only. Off for
 * everyone until activated per user: with it off, the share cannot be written
 * and nothing in the app changes.
 *
 * Guests never see it, so they read it as off without a lookup.
 *
 * @api
 */
class TransactionShare
{
    /**
     * Resolve the feature's initial value.
     */
    public function resolve(?User $user): bool
    {
        return false;
    }
}

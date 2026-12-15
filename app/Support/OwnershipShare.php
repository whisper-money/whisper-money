<?php

namespace App\Support;

use App\Models\Transaction;

/**
 * The owner's slice of an amount, the PHP twin of
 * {@see Transaction::OWNED_AMOUNT_SQL}.
 *
 * Worked out in integers, in hundredths of a percent, so a two-decimal share
 * such as 35.71 % rounds exactly like MySQL's decimal arithmetic does: per
 * amount, half away from zero, with no float drift at the half.
 */
final class OwnershipShare
{
    /**
     * The share that applies to a transaction, in percent: its own override
     * when it has one, else its account's, else all of it. The PHP twin of
     * {@see Transaction::EFFECTIVE_SHARE_SQL}. The override may come straight
     * from the decimal column as a string.
     */
    public static function effective(float|int|string|null $override, float|int|null $accountShare): float
    {
        return (float) ($override ?? $accountShare ?? 100);
    }

    /**
     * The share of $amount a $percentage (0-100, at most two decimals) owns.
     * Null reads as full ownership.
     */
    public static function of(int $amount, float|int|null $percentage): int
    {
        $hundredths = (int) round(($percentage ?? 100) * 100);

        if ($hundredths >= 10000) {
            return $amount;
        }

        $weighed = intdiv(abs($amount) * $hundredths + 5000, 10000);

        return $amount < 0 ? -$weighed : $weighed;
    }
}

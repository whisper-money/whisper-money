<?php

namespace App\Services\Subscriptions;

use Illuminate\Support\Facades\Cache;
use Laravel\Cashier\Subscription;

/**
 * What Stripe will charge for a subscription's next invoice: the amount due on
 * its upcoming-invoice preview, so a promotion code, a coupon or tax is quoted
 * as charged rather than the price's list amount.
 *
 * Cached per subscription, because the trial banner asks on every page of the
 * trial's last week. A failed preview is kept briefly so an outage does not
 * slow every page.
 */
class UpcomingCharge
{
    /** Followed by the subscription id. Tests seed it by name. */
    private const CACHE_PREFIX = 'trial-first-charge:';

    /**
     * The next charge, or null when Stripe could not preview it or nothing is
     * due (a 100% code): either way there is no figure worth quoting.
     *
     * @return array{amount: int, currency: string}|null
     */
    public function for(Subscription $subscription): ?array
    {
        $invoice = $this->upcomingInvoice($subscription);

        return $invoice === null || $invoice['amount'] <= 0 ? null : $invoice;
    }

    /**
     * @return array{amount: int, currency: string}|null
     */
    private function upcomingInvoice(Subscription $subscription): ?array
    {
        $key = self::CACHE_PREFIX.$subscription->id;

        if (Cache::has($key)) {
            return Cache::get($key)['invoice'];
        }

        $invoice = rescue(function () use ($subscription): ?array {
            $preview = $subscription->upcomingInvoice();

            return $preview === null ? null : [
                'amount' => $preview->rawAmountDue(),
                'currency' => (string) $preview->asStripeInvoice()->currency,
            ];
        });

        Cache::put($key, ['invoice' => $invoice], $invoice === null ? now()->addMinutes(10) : now()->addHours(6));

        return $invoice;
    }
}

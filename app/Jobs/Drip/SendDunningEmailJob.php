<?php

namespace App\Jobs\Drip;

use App\Enums\DunningStep;
use App\Models\FailedInvoice;
use App\Models\Subscription;
use App\Models\User;
use Laravel\Cashier\Cashier;
use Stripe\Invoice as StripeInvoice;
use Stripe\Subscription as StripeSubscription;

/**
 * Sends one step of the dunning sequence for one failed invoice. The mail log
 * is keyed on the invoice and the step, so every step goes out once per
 * invoice however many webhooks or scheduler runs ask for it.
 *
 * Whether the invoice is still owed is checked again when the job runs, from
 * the local copies the webhooks keep up to date: a payment that went through
 * in the meantime must not be chased. A local `active` is the one state those
 * copies cannot settle, so that one asks Stripe for the invoice.
 */
abstract class SendDunningEmailJob extends SendDripEmailJob
{
    /**
     * A renewal Stripe is retrying: `past_due`, or `active` when our copy
     * missed the move to `past_due` (see {@see isStillOwedInStripe()}).
     *
     * @var list<string>
     */
    public const RETRYING_STATUSES = [StripeSubscription::STATUS_PAST_DUE, StripeSubscription::STATUS_ACTIVE];

    public function __construct(
        User $user,
        public FailedInvoice $invoice,
        public DunningStep $step,
    ) {
        parent::__construct($user);
    }

    /**
     * The email for where the invoice is: a payment the bank holds for 3D
     * Secure is not fixed by a new card, so it is asked to be confirmed.
     */
    public static function for(FailedInvoice $invoice, DunningStep $step): self
    {
        return $invoice->action_required_at !== null
            ? new SendPaymentActionRequiredEmailJob($invoice->user, $invoice, $step)
            : new SendPaymentFailedEmailJob($invoice->user, $invoice, $step);
    }

    /**
     * Subscription statuses the first email of the sequence goes out in.
     *
     * @return list<string>
     */
    abstract protected function firstEmailStatuses(): array;

    protected function emailIdentifier(): string
    {
        return $this->invoice->stripe_invoice_id.':'.$this->step->value;
    }

    /**
     * Sent while the invoice is open and the subscription is still running,
     * not to someone who already chose to leave.
     */
    protected function shouldSend(): bool
    {
        $this->invoice->refresh();
        /** @var Subscription|null $subscription */
        $subscription = $this->invoice->subscription;

        if (! $this->invoice->isOpen() || $subscription === null || $subscription->canceled()) {
            return false;
        }

        // A reminder only while Stripe is still retrying a renewal.
        $statuses = $this->step->isReminder() ? self::RETRYING_STATUSES : $this->firstEmailStatuses();

        if (! in_array($subscription->stripe_status, $statuses, true)) {
            return false;
        }

        return $subscription->stripe_status !== StripeSubscription::STATUS_ACTIVE || $this->isStillOwedInStripe();
    }

    /**
     * A failed renewal makes Stripe's subscription `past_due`, but our copy can
     * still say `active`: Cashier writes whatever `customer.subscription.updated`
     * lands last, and Stripe does not deliver events in order. `active` is
     * also what a paid invoice leaves, and when `invoice.paid` arrived before
     * the failure it closed no row, so Stripe settles which one it is. A
     * closed invoice closes the row, so nothing asks again.
     */
    private function isStillOwedInStripe(): bool
    {
        $invoice = Cashier::stripe()->invoices->retrieve($this->invoice->stripe_invoice_id);

        if ($invoice->status === StripeInvoice::STATUS_OPEN) {
            return true;
        }

        $this->invoice->forceFill(['resolved_at' => now()])->save();

        return false;
    }
}

<?php

namespace App\Jobs\Drip;

use App\Enums\DunningStep;
use App\Models\FailedInvoice;
use App\Models\Subscription;
use App\Models\User;
use Laravel\Cashier\Cashier;
use Stripe\Exception\InvalidRequestException;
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
 * copies cannot settle, so that one asks Stripe.
 */
abstract class SendDunningEmailJob extends SendDripEmailJob
{
    /**
     * Retries for a Stripe read that failed: the first email is the one most
     * worth getting out, and Stripe is rarely down for long.
     *
     * @var list<int>
     */
    public array $backoff = [60, 300, 900];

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
     * Sent while the invoice is open and the subscription is still billed,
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

        // A reminder only while the renewal is still owed.
        $statuses = $this->step->isReminder() ? Subscription::BILLING_STATUSES : $this->firstEmailStatuses();

        if (! in_array($subscription->stripe_status, $statuses, true)) {
            return false;
        }

        return $subscription->stripe_status !== StripeSubscription::STATUS_ACTIVE
            || $this->confirmOwedInStripeOrClose($subscription);
    }

    /**
     * A failed renewal makes Stripe's subscription `past_due`, but our copy can
     * still say `active` (see {@see Subscription::syncBillingStatusFromStripe()}).
     * `active` is also what a paid invoice leaves, and when `invoice.paid`
     * arrived before the failure it closed no row, so Stripe settles which one
     * it is, and our copy is put right on the way for the payment banner. An
     * invoice Stripe no longer has open closes the row, so nothing asks again.
     *
     * Any other Stripe error is left to the queue's retries.
     */
    private function confirmOwedInStripeOrClose(Subscription $subscription): bool
    {
        try {
            $subscription->syncBillingStatusFromStripe();
            $isOpen = Cashier::stripe()->invoices->retrieve($this->invoice->stripe_invoice_id)->status === StripeInvoice::STATUS_OPEN;
        } catch (InvalidRequestException) {
            // Stripe no longer has it: nothing left to chase.
            $isOpen = false;
        }

        if (! $isOpen) {
            $this->invoice->forceFill(['resolved_at' => now()])->save();
        }

        return $isOpen;
    }
}

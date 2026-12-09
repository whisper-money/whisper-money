<?php

namespace App\Jobs\Drip;

use App\Enums\DripEmailType;
use App\Mail\Drip\PaymentFailedEmail;
use App\Models\Subscription;
use Illuminate\Mail\Mailable;

class SendPaymentFailedEmailJob extends SendDunningEmailJob
{
    protected function emailType(): DripEmailType
    {
        return DripEmailType::PaymentFailed;
    }

    protected function buildMail(): Mailable
    {
        return new PaymentFailedEmail($this->user, $this->invoice, $this->step);
    }

    /**
     * Stripe reports a payment that needs the bank's confirmation as a
     * failure too; the confirmation email covers that one, so a card that
     * was never declined is not called declined.
     */
    protected function shouldSend(): bool
    {
        return parent::shouldSend() && $this->invoice->action_required_at === null;
    }

    /**
     * A renewal Stripe is retrying. Not an `incomplete` subscription, whose
     * checkout shows the decline itself.
     *
     * @return list<string>
     */
    protected function firstEmailStatuses(): array
    {
        return Subscription::BILLING_STATUSES;
    }
}

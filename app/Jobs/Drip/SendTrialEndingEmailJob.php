<?php

namespace App\Jobs\Drip;

use App\Enums\DripEmailType;
use App\Mail\Drip\TrialEndingEmail;
use App\Models\User;
use App\Services\Subscriptions\UpcomingCharge;
use Carbon\CarbonImmutable;
use Illuminate\Mail\Mailable;

class SendTrialEndingEmailJob extends SendDripEmailJob
{
    public function __construct(
        User $user,
        public CarbonImmutable $trialEndsAt,
    ) {
        parent::__construct($user);
    }

    protected function emailType(): DripEmailType
    {
        return DripEmailType::TrialEnding;
    }

    protected function buildMail(): Mailable
    {
        return new TrialEndingEmail($this->user, $this->trialEndsAt, $this->firstCharge());
    }

    /**
     * Asked of Stripe when the job runs rather than read off the webhook: the
     * payload only carries the price's list amount, which a promotion code or
     * tax makes wrong. Fresh rather than the banner's cached figure, so a code
     * applied in the last few hours counts. Null leaves the figure out.
     *
     * @return array{amount: int, currency: string}|null
     */
    private function firstCharge(): ?array
    {
        $subscription = $this->user->subscription('default');

        return $subscription === null ? null : app(UpcomingCharge::class)->for($subscription, fresh: true);
    }

    /**
     * Keyed on the trial rather than the type, so someone who starts a second
     * trial later still gets warned, while a redelivered webhook does not
     * produce a second email for the same trial.
     */
    protected function emailIdentifier(): string
    {
        return $this->trialEndsAt->toDateString();
    }
}

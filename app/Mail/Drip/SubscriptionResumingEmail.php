<?php

namespace App\Mail\Drip;

use App\Models\User;
use App\Services\Subscriptions\UpcomingCharge;
use App\Support\Money;
use Carbon\CarbonImmutable;

/**
 * The heads-up a few days before a paused plan resumes on its own: the day,
 * and what will be charged then, so the charge never comes as a surprise.
 * Billing mail, so it is not marketing and always goes out.
 */
class SubscriptionResumingEmail extends DripMail
{
    /**
     * @param  array{amount: int, currency: string}|null  $charge  What Stripe will charge
     *                                                             ({@see UpcomingCharge}), or null to
     *                                                             name the date without a figure.
     */
    public function __construct(
        User $user,
        public CarbonImmutable $resumesAt,
        public ?array $charge,
    ) {
        parent::__construct($user);
    }

    protected function dripSubject(): string
    {
        return __('Your Whisper Money plan resumes on :date', ['date' => $this->resumesOn()]);
    }

    protected function template(): string
    {
        return 'mail.drip.subscription-resuming';
    }

    protected function repliesToSender(): bool
    {
        return true;
    }

    /**
     * `resumesOn`, not `resumesAt`: a Mailable's public properties overwrite
     * the view data of the same name (see {@see TrialEndingEmail::contentData()}).
     *
     * @return array<string, mixed>
     */
    protected function contentData(): array
    {
        return [
            'resumesOn' => $this->resumesOn(),
            'amount' => $this->charge === null ? null : Money::format($this->charge['amount'], $this->charge['currency']),
        ];
    }

    /**
     * The day the plan resumes, as the reader's calendar has it.
     */
    private function resumesOn(): string
    {
        return $this->resumesAt
            ->setTimezone($this->user->localTimezone())
            ->locale(app()->getLocale())
            ->isoFormat('LL');
    }
}

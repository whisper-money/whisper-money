<?php

namespace App\Mail\Drip;

use App\Mail\Concerns\LocalisesTrialEnd;
use App\Models\User;
use App\Services\Subscriptions\TrialProgress;
use App\Services\Subscriptions\UpcomingCharge;
use App\Support\Money;
use Carbon\CarbonImmutable;

class TrialEndingEmail extends DripMail
{
    use LocalisesTrialEnd;

    /**
     * @param  array{amount: int, currency: string}|null  $charge  What Stripe will charge
     *                                                             ({@see UpcomingCharge}), or null to
     *                                                             name the date without a figure.
     */
    public function __construct(
        User $user,
        public CarbonImmutable $trialEndsAt,
        public ?array $charge,
    ) {
        parent::__construct($user);
    }

    protected function dripSubject(): string
    {
        return __('Your free trial ends on :date', ['date' => $this->localTrialEnd()->isoFormat('LL')]);
    }

    protected function template(): string
    {
        return 'mail.drip.trial-ending';
    }

    protected function repliesToSender(): bool
    {
        return true;
    }

    /**
     * The trial's progress is counted when the email is rendered rather than
     * when the webhook landed, so the numbers are the ones the reader finds if
     * they open the app.
     *
     * Deliberately not called `trialEndsAt`: a Mailable's public properties are
     * assigned to the view *after* the data passed to Content::with, so a key
     * that shares a name with the promoted `$trialEndsAt` above is silently
     * overwritten by the raw UTC value and the localisation below never
     * reaches the template.
     *
     * @return array<string, mixed>
     */
    protected function contentData(): array
    {
        return [
            'trialEndsAtLocal' => $this->localTrialEnd(),
            'amount' => $this->charge === null ? null : Money::format($this->charge['amount'], $this->charge['currency']),
            'progress' => $this->progress(),
        ];
    }

    /**
     * @return array{synced: int, categorizedPercent: int}|null
     */
    private function progress(): ?array
    {
        $subscription = $this->user->subscription('default');

        return $subscription === null ? null : app(TrialProgress::class)->for($this->user, $subscription);
    }
}

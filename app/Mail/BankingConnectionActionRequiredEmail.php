<?php

namespace App\Mail;

use App\Actions\OpenBanking\RequireUserAction;
use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionUserAction;
use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Bus\Queueable;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Mail\Mailable;
use Illuminate\Mail\Mailables\Content;
use Illuminate\Mail\Mailables\Envelope;
use Illuminate\Queue\Middleware\RateLimited;
use Illuminate\Queue\SerializesModels;

/**
 * The email a connection sends its owner once, when it comes to need them
 * (see {@see RequireUserAction}). One mail for every
 * reason: what happened varies with the reason, what to do with the provider.
 */
class BankingConnectionActionRequiredEmail extends Mailable implements ShouldQueue
{
    use Queueable, SerializesModels;

    /**
     * The number of times the job may be attempted.
     *
     * @var int
     */
    public $tries = 5;

    /**
     * The number of seconds to wait before retrying the job.
     *
     * @var array<int, int>
     */
    public $backoff = [2, 5, 10, 30];

    /**
     * The reason travels with the mail rather than being read off the
     * connection when it is sent, since a queued mail reloads the model and
     * the user may have reconnected in between.
     */
    public function __construct(
        public User $user,
        public BankingConnection $bankingConnection,
        public BankingConnectionActionReason $reason,
    ) {
        $this->onQueue('emails');
    }

    public function envelope(): Envelope
    {
        $subject = $this->action() === BankingConnectionUserAction::Reconnect
            ? 'Action required: reconnect :provider'
            : 'Action required: :provider connection needs attention';

        return new Envelope(
            subject: __($subject, ['provider' => $this->bankingConnection->aspsp_name]),
        );
    }

    public function content(): Content
    {
        $reconnects = $this->action() === BankingConnectionUserAction::Reconnect;

        return new Content(
            markdown: 'mail.banking-connection-action-required',
            with: [
                'userName' => $this->user->name,
                'providerName' => $this->bankingConnection->aspsp_name,
                'whatHappened' => $this->whatHappened(),
                'reconnects' => $reconnects,
                'actionUrl' => $reconnects
                    ? route('open-banking.reconnect', $this->bankingConnection)
                    : route('settings.connections.index'),
            ],
        );
    }

    private function action(): BankingConnectionUserAction
    {
        return $this->bankingConnection->userAction();
    }

    private function whatHappened(): string
    {
        $provider = ['provider' => $this->bankingConnection->aspsp_name];

        return match ($this->reason) {
            BankingConnectionActionReason::ConsentExpired => __('Your :provider connection has expired, so we cannot sync new transactions.', $provider),
            BankingConnectionActionReason::AuthFailed => __('We no longer have access to your :provider account, so we cannot sync new transactions.', $provider),
            BankingConnectionActionReason::SyncKeepsFailing => __('We have not been able to sync your :provider connection for a while, so we stopped trying on our own.', $provider),
            BankingConnectionActionReason::BankKeepsRejecting => __(':provider has not accepted our syncs of your connection for over a day, so we cannot bring in new transactions.', $provider),
        };
    }

    /**
     * Get the middleware the job should pass through.
     *
     * @return array<int, object>
     */
    public function middleware(): array
    {
        return [(new RateLimited('emails'))->releaseAfter(1)];
    }
}

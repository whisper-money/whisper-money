<?php

namespace App\Mail\Drip;

use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Database\Eloquent\Collection;

class BankReconnectEmail extends DripMail
{
    /**
     * @param  Collection<int, BankingConnection>  $bankingConnections  The broken connections, at least one.
     * @param  bool  $isFollowUp  Whether a reminder about one of them already went out, so this one says they are still broken.
     */
    public function __construct(User $user, public Collection $bankingConnections, public bool $isFollowUp = false)
    {
        parent::__construct($user);
    }

    protected function dripSubject(): string
    {
        $provider = $this->bankingConnections->first()?->aspsp_name;

        return match (true) {
            $this->bankingConnections->count() > 1 => $this->isFollowUp ? __('Your banks are still not syncing') : __('Your banks have stopped syncing'),
            default => $this->isFollowUp ? __(':provider is still not syncing', ['provider' => $provider]) : __(':provider has stopped syncing', ['provider' => $provider]),
        };
    }

    protected function template(): string
    {
        return 'mail.drip.bank-reconnect';
    }

    /**
     * @return array<string, mixed>
     */
    protected function contentData(): array
    {
        return [
            'heading' => $this->dripSubject(),
            'connections' => $this->bankingConnections
                ->map(fn (BankingConnection $connection): array => [
                    'providerName' => $connection->aspsp_name,
                    'brokenOn' => $connection->broken_at?->locale(app()->getLocale())->isoFormat('LL'),
                    'isExpired' => $connection->isExpired(),
                    'reconnectsFromEmail' => $connection->isEnableBanking(),
                    'reconnectUrl' => $this->reconnectUrl($connection),
                ])
                ->all(),
        ];
    }

    /**
     * Straight into the bank's consent screen for an Enable Banking connection,
     * the same link the in-app banner offers. An API-key provider is fixed by
     * updating its credentials, which happens on the connections page.
     */
    private function reconnectUrl(BankingConnection $connection): string
    {
        if ($connection->isEnableBanking()) {
            return route('open-banking.reconnect', [$connection, ...$this->utmParameters()]);
        }

        return route('settings.connections.index', $this->utmParameters());
    }

    protected function repliesToSender(): bool
    {
        return true;
    }
}

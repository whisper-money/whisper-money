<?php

namespace App\Mail\Drip;

use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Database\Eloquent\Collection;

class BankReconnectEmail extends DripMail
{
    /**
     * @param  Collection<int, BankingConnection>  $bankingConnections  The broken connections, at least one.
     */
    public function __construct(User $user, public Collection $bankingConnections)
    {
        parent::__construct($user);
    }

    protected function dripSubject(): string
    {
        if ($this->bankingConnections->count() > 1) {
            return __('Your banks have stopped syncing');
        }

        return __(':provider has stopped syncing', [
            'provider' => $this->bankingConnections->first()?->aspsp_name,
        ]);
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

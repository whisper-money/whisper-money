<?php

namespace App\Services\Banking;

use App\Contracts\BankingProviderInterface;
use App\Models\BankingConnection;

/**
 * Reads which bank accounts an EnableBanking connection's current session covers.
 */
class EnableBankingSessionAccounts
{
    public function __construct(private BankingProviderInterface $provider) {}

    /**
     * The uids of the accounts the connection's session currently covers.
     *
     * The session may list accounts as plain uids or as objects carrying one;
     * entries without a uid are dropped. Provider failures are not caught.
     *
     * @return list<string>
     */
    public function uids(BankingConnection $connection): array
    {
        $session = $this->provider->getSession($connection->session_id);

        return collect($session['accounts_data'] ?? $session['accounts'] ?? [])
            ->map(fn (mixed $account): mixed => is_array($account) ? ($account['uid'] ?? null) : $account)
            ->filter(fn (mixed $uid): bool => is_string($uid) && $uid !== '')
            ->unique()
            ->values()
            ->all();
    }
}

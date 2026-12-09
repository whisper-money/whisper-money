<?php

namespace App\Http\Controllers\OpenBanking\Concerns;

use App\Enums\BankingConnectionStatus;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\User;
use App\Services\AccountUserCurrencyService;
use App\Services\Banking\Formatters\AccountNameFormatter;
use App\Support\BankLogo;

trait CreatesAccountsFromPending
{
    /**
     * The shared bank row (`user_id = null`) for the connection's institution,
     * created on first use. Its logo is filled from the connection only when the
     * row has none yet and the connection's logo is on the accepted list.
     */
    private function sharedBankFor(BankingConnection $connection): Bank
    {
        $logo = BankLogo::acceptedOrNull($connection->aspsp_logo);

        $bank = Bank::firstOrCreate(
            ['name' => $connection->aspsp_name, 'user_id' => null],
            ['name' => $connection->aspsp_name, 'logo' => $logo],
        );

        if (! $bank->logo && $logo !== null) {
            $bank->update(['logo' => $logo]);
        }

        return $bank;
    }

    /**
     * Auto-create all pending accounts from a banking connection without user interaction.
     *
     * This resolves the correct account type based on the provider (Investment for
     * Indexa Capital, Binance, Bitpanda, and Coinbase; Checking for everything else) and clears the
     * pending data once accounts have been created.
     */
    private function createAccountsFromPending(User $user, BankingConnection $connection, AccountUserCurrencyService $accountUserCurrencyService): void
    {
        $bank = $this->sharedBankFor($connection);

        $accountType = $connection->provider->defaultAccountType();

        foreach ($connection->mappablePendingAccounts() as $accountData) {
            $uid = $accountData['uid'];

            $currency = $accountUserCurrencyService->resolveImportedCurrency($accountData['currency'] ?? null, $user);
            $name = AccountNameFormatter::format($accountData, $connection->aspsp_name.' Account');

            $account = $user->accounts()->create([
                'name' => $name,
                'bank_id' => $bank->id,
                'currency_code' => $currency,
                'type' => $accountType->value,
                'banking_connection_id' => $connection->id,
                'external_account_id' => $uid,
                'iban' => $accountData['account_id']['iban'] ?? null,
            ]);

            $accountUserCurrencyService->syncFromFirstAccount($account);
        }

        $connection->update([
            'status' => BankingConnectionStatus::Active,
            'pending_accounts_data' => null,
        ]);
    }
}

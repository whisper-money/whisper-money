<?php

namespace App\Services\Banking\Sync;

use App\Contracts\BankingConnectionSyncer;

/**
 * Sensible defaults for the common provider shape: an API-key integration that
 * never expires. Consent-based providers override expires().
 */
abstract class AbstractBankingConnectionSyncer implements BankingConnectionSyncer
{
    public function expires(): bool
    {
        return false;
    }
}

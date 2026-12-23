<?php

namespace App\Exceptions\Banking;

use Exception;
use Illuminate\Contracts\Debug\ShouldntReport;
use Throwable;

class TransientBankingProviderException extends Exception implements CarriesBankingOperation, ShouldntReport
{
    /**
     * The code Enable Banking gives a failure inside the bank's own connector
     * (`400 ASPSP_ERROR`).
     */
    public const string BANK_CONNECTOR_FAILURE = 'ASPSP_ERROR';

    public function __construct(
        string $message,
        public readonly ?string $provider = null,
        public readonly ?int $statusCode = null,
        public readonly ?string $providerCode = null,
        public readonly ?string $operation = null,
        ?Throwable $previous = null,
    ) {
        parent::__construct($message, 0, $previous);
    }

    /**
     * Whether the bank behind the provider failed, rather than the provider
     * itself. Usually a blip; one that persists is the session we hold with
     * that bank being stuck.
     */
    public function isBankConnectorFailure(): bool
    {
        return $this->providerCode === self::BANK_CONNECTOR_FAILURE;
    }

    /**
     * What to tell a user who was waiting on the provider when it failed: the
     * outage is not theirs to fix, only to wait out.
     */
    public function userMessage(): string
    {
        return __("The bank connection service isn't responding right now. Please try again in a moment.");
    }
}

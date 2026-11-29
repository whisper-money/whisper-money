<?php

namespace App\Exceptions\Banking;

use Exception;
use Illuminate\Contracts\Debug\ShouldntReport;
use Throwable;

class TransientBankingProviderException extends Exception implements CarriesBankingOperation, ShouldntReport
{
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
     * What to tell a user who was waiting on the provider when it failed: the
     * outage is not theirs to fix, only to wait out.
     */
    public function userMessage(): string
    {
        return __("The bank connection service isn't responding right now. Please try again in a moment.");
    }
}

<?php

namespace App\Exceptions\Banking;

use Exception;
use Illuminate\Http\Client\RequestException;

/**
 * Enable Banking refused a request with a 401 or 403 that names no session or
 * bank-side reason: our application's own credentials (the JWT signed with the
 * app key) were rejected.
 *
 * The user-fixable refusals are classified before this one is raised - an
 * expired or closed session asks for a reconnect, a PSU-action 403 is a
 * transient bank fault - so what is left is ours to fix, and reconnecting would
 * not help. It is deliberately not a RequestException: the sync job reads any
 * 401/403 RequestException as the user's credentials being revoked, and with a
 * broken app key that would email every Enable Banking user in a single cycle.
 *
 * Unlike TransientBankingProviderException it is reported: nothing retries it
 * away, so it has to reach us. `bootstrap/app.php` throttles it, because every
 * connection hits it on every cycle while it lasts.
 *
 * Raised by elimination, so it is a strong guess rather than proof: the syncer
 * asks for the session before letting it stand, and a session that answers as
 * no longer authorized turns it into the user's expired consent after all.
 */
class EnableBankingAppAuthenticationException extends Exception implements CarriesBankingOperation
{
    public function __construct(
        public readonly int $statusCode,
        public readonly ?string $operation,
        public readonly ?string $path,
        RequestException $previous,
    ) {
        parent::__construct(
            "EnableBanking rejected our application's credentials with {$statusCode} on {$path}.",
            0,
            $previous,
        );
    }
}

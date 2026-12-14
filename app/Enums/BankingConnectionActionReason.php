<?php

namespace App\Enums;

/**
 * Why a bank connection stopped syncing until its owner acts. Only failures
 * the user has to fix land here; an outage our retries ride out never does.
 *
 * Every reason gets the same notices (one email when the connection breaks,
 * the app-wide banner, the reconnect reminders and the notice on the
 * connections page); what the user is asked to do depends on the provider,
 * see {@see BankingConnectionUserAction}.
 *
 * Adding a case: `status()` and the mailable's copy fail loudly until they
 * cover it; the TypeScript union in `resources/js/types/banking.ts` does not,
 * so update it too.
 */
enum BankingConnectionActionReason: string
{
    /** The consent the bank granted ran out, or the bank ended the session. */
    case ConsentExpired = 'consent_expired';

    /** The provider rejected our credentials (401/403). */
    case AuthFailed = 'auth_failed';

    /** The sync failed for every scheduled retry, which have now run out. */
    case SyncKeepsFailing = 'sync_failing';

    /**
     * The status the connection is left in: an expired consent keeps its own,
     * everything else is an error.
     */
    public function status(): BankingConnectionStatus
    {
        return $this === self::ConsentExpired
            ? BankingConnectionStatus::Expired
            : BankingConnectionStatus::Error;
    }
}

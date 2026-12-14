<?php

namespace App\Actions\OpenBanking;

use App\Enums\BankingConnectionActionReason;
use App\Mail\BankingConnectionActionRequiredEmail;
use App\Models\BankingConnection;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Facades\Mail;

/**
 * The one way a connection comes to need its owner: whatever broke it (an
 * expired consent, rejected credentials, a sync that kept failing), it ends in
 * the same state and the user hears about it the same way.
 *
 * The state is what the app-wide banner, the reconnect reminders and the
 * connections page read (see {@see BankingConnection::requiresUserAction()}).
 * The email goes out once per break: a connection already waiting on the user
 * keeps its reason current but is not emailed again, and it only can be once
 * a successful sync has cleared the reason.
 */
class RequireUserAction
{
    /**
     * @param  array<string, mixed>  $attributes  Anything else the caller writes
     *                                            in the same update, such as the
     *                                            error message.
     */
    public function handle(
        BankingConnection $connection,
        BankingConnectionActionReason $reason,
        array $attributes = [],
    ): void {
        $isNewBreak = $connection->action_required_reason === null;

        $connection->update([
            ...$attributes,
            'status' => $reason->status(),
            'action_required_reason' => $reason,
        ]);

        if (! $isNewBreak) {
            return;
        }

        Log::info('Banking connection requires user action', [
            ...$connection->logContext(),
            'reason' => $reason->value,
        ]);

        $user = $connection->user;

        if ($user?->canReceiveEmails()) {
            Mail::to($user)->send(new BankingConnectionActionRequiredEmail($user, $connection, $reason));
        }
    }
}

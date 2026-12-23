<?php

namespace App\Actions\OpenBanking;

use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Jobs\SyncBankingConnectionJob;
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
 * An errored connection also leaves the scheduled rotation, by spending what
 * is left of its retry budget: retrying it would only fail again until the
 * user acts. The exception is a reason that keeps it in (see
 * {@see BankingConnectionActionReason::leavesScheduledRotation()}): its budget
 * is left alone, so the next scheduled sync still tries it.
 * The email goes out once per break: a connection already waiting on the user
 * keeps its reason current but is not emailed again, and it only can be once
 * a successful sync or a reconnect has cleared the reason. A manual retry or
 * new credentials do not clear it, so a retry that fails again stays quiet.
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
            ...$this->leaveScheduledRotation($connection, $reason, $attributes),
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

    /**
     * An expired connection is out of the rotation by its status; an errored
     * one only once its retry budget is spent, unless its reason keeps it in.
     *
     * @param  array<string, mixed>  $attributes
     * @return array<string, int>
     */
    private function leaveScheduledRotation(
        BankingConnection $connection,
        BankingConnectionActionReason $reason,
        array $attributes,
    ): array {
        if ($reason->status() !== BankingConnectionStatus::Error || ! $reason->leavesScheduledRotation()) {
            return [];
        }

        $failures = $attributes['consecutive_sync_failures'] ?? $connection->consecutive_sync_failures;

        return ['consecutive_sync_failures' => max($failures, SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES)];
    }
}

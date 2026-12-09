<?php

namespace App\Console\Commands;

use App\Jobs\Drip\SendBankReconnectEmailJob;
use App\Models\BankingConnection;
use Illuminate\Console\Command;

/**
 * One-off, run by hand and never scheduled: the reconnect reminder for the
 * connections that were already broken for longer than the last step when the
 * reminders shipped, which the daily `email:bank-reconnect` will never reach.
 *
 * It sends the last step's email, so a connection the daily run already
 * reminded at that step is left out, and running this twice sends nothing new.
 */
class SendBankReconnectBackfillCommand extends Command
{
    protected $signature = 'email:bank-reconnect-backfill
        {--dry-run : Print how many emails would go out without sending any}';

    protected $description = 'One-off: send the bank-reconnect reminder to users whose connection broke more than 10 days ago';

    public function handle(): int
    {
        if (! config('mail.drip_emails_enabled')) {
            $this->info('Drip emails are disabled. Nothing to do.');

            return self::SUCCESS;
        }

        $isDryRun = (bool) $this->option('dry-run');
        $afterDays = max(SendBankReconnectEmailJob::REMINDER_DAYS);

        $connections = BankingConnection::query()
            ->awaitingReconnectReminder()
            ->where('broken_at', '<=', now()->subDays($afterDays));

        $candidates = (clone $connections)->count();
        $emails = 0;
        $connectionsCovered = 0;

        foreach (SendBankReconnectEmailJob::perUser($connections, $afterDays) as $job) {
            if (! $job->wouldSend()) {
                continue;
            }

            $emails++;
            $connectionsCovered += $job->dueConnections()->count();

            if (! $isDryRun) {
                // A fresh job: the checked one carries the connections it
                // worked out, and the queue must work them out again.
                dispatch(new SendBankReconnectEmailJob($job->user, $job->connectionIds, $afterDays));
            }
        }

        $this->info("Broken for more than {$afterDays} days and not reconnected: {$candidates} connection(s).");
        $this->info($isDryRun
            ? "Would queue {$emails} email(s) covering {$connectionsCovered} connection(s). Dry run: nothing was sent."
            : "Queued {$emails} email(s) covering {$connectionsCovered} connection(s).");

        return self::SUCCESS;
    }
}

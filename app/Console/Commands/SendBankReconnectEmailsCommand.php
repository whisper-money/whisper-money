<?php

namespace App\Console\Commands;

use App\Jobs\Drip\SendBankReconnectEmailJob;
use App\Models\BankingConnection;
use Illuminate\Console\Command;

class SendBankReconnectEmailsCommand extends Command
{
    /**
     * How many days late a reminder may still go out, so a missed run (or a
     * connection the sync only flagged late) does not cost the user theirs.
     * It is also why the schedule never reaches a connection broken long
     * before this shipped: those are `email:bank-reconnect-backfill`'s.
     */
    private const CATCH_UP_DAYS = 7;

    protected $signature = 'email:bank-reconnect';

    protected $description = 'Remind users whose bank connection broke 3 and 10 days ago, and is still broken, to reconnect it';

    public function handle(): int
    {
        if (! config('mail.drip_emails_enabled')) {
            $this->info('Drip emails are disabled. Nothing to do.');

            return self::SUCCESS;
        }

        $connectionsByStep = [];

        // Re-dispatching every day of the window is free: the job keys its mail
        // log on the connection, the breakage and the step, and drops repeats.
        foreach (SendBankReconnectEmailJob::REMINDER_DAYS as $afterDays) {
            $connectionsByStep[$afterDays] = BankingConnection::query()
                ->awaitingReconnectReminder()
                ->where('broken_at', '<=', now()->subDays($afterDays))
                ->where('broken_at', '>', now()->subDays($afterDays + self::CATCH_UP_DAYS));
        }

        $jobs = SendBankReconnectEmailJob::perUser($connectionsByStep);

        foreach ($jobs as $job) {
            dispatch($job);
        }

        $queued = count($jobs);

        $this->info("Dispatched {$queued} bank-reconnect job(s); each drops what was already sent.");

        return self::SUCCESS;
    }
}

<?php

namespace App\Console\Commands;

use App\Models\Newsletter;
use App\Services\Newsletter\NewsletterService;
use Illuminate\Console\Command;

class SendScheduledNewslettersCommand extends Command
{
    protected $signature = 'newsletters:send-scheduled';

    protected $description = 'Send every scheduled newsletter whose time has come, and resume any stalled fan-out';

    public function handle(NewsletterService $newsletters): int
    {
        $sent = 0;

        Newsletter::query()->due()->each(function (Newsletter $newsletter) use ($newsletters, &$sent): void {
            if ($newsletters->sendScheduled($newsletter)) {
                $this->info("Sending newsletter {$newsletter->id}: {$newsletter->subject_en}");
                $sent++;
            }
        });

        $resumed = $newsletters->resumeStalled();

        if ($resumed > 0) {
            $this->warn("Resumed the fan-out of {$resumed} newsletter(s) stuck in sending.");
        }

        if ($sent === 0) {
            $this->info('No scheduled newsletters are due.');
        }

        return self::SUCCESS;
    }
}

<?php

namespace App\Jobs;

use App\Models\Newsletter;
use App\Services\Newsletter\NewsletterService;
use Illuminate\Bus\Queueable;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Foundation\Bus\Dispatchable;
use Illuminate\Queue\InteractsWithQueue;
use Illuminate\Queue\SerializesModels;

/**
 * Fans a newsletter that was just claimed for sending out to its recipients,
 * off the admin's request: thousands of rows and jobs are not something to
 * write while a browser waits. Safe to retry (see
 * {@see NewsletterService::dispatch()}).
 */
class DispatchNewsletterJob implements ShouldQueue
{
    use Dispatchable, InteractsWithQueue, Queueable, SerializesModels;

    /**
     * The number of times the job may be attempted.
     *
     * @var int
     */
    public $tries = 3;

    /**
     * The number of seconds to wait before retrying the job.
     *
     * @var array<int, int>
     */
    public $backoff = [10, 60];

    public function __construct(public Newsletter $newsletter) {}

    public function handle(NewsletterService $newsletters): void
    {
        $newsletters->dispatch($this->newsletter);
    }
}

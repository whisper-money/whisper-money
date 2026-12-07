<?php

namespace App\Jobs;

use App\Enums\NewsletterRecipientStatus;
use App\Mail\NewsletterMail;
use App\Models\NewsletterRecipient;
use Illuminate\Bus\Queueable;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Foundation\Bus\Dispatchable;
use Illuminate\Mail\SentMessage;
use Illuminate\Queue\InteractsWithQueue;
use Illuminate\Queue\Middleware\RateLimited;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Mail;
use Symfony\Component\Mime\Message;
use Throwable;

/**
 * Sends one reader's copy of a newsletter and records how it went on their
 * {@see NewsletterRecipient} row.
 *
 * Carries the row's id rather than the model, so a job that outlives its row
 * does nothing instead of failing to unserialize. Only a `queued` row is sent,
 * under a lock, so the same job dispatched twice (a fan-out retried after a
 * crash) still sends once.
 */
class SendNewsletterJob implements ShouldQueue
{
    use Dispatchable, InteractsWithQueue, Queueable;

    /**
     * How many times sending may throw before the copy is given up on. The
     * attempts the `emails` rate limiter releases do not count against it;
     * {@see retryUntil()} bounds those.
     *
     * @var int
     */
    public $maxExceptions = 3;

    /**
     * The number of seconds to wait before retrying the job.
     *
     * @var array<int, int>
     */
    public $backoff = [5, 30, 120];

    public function __construct(public string $recipientId)
    {
        $this->onQueue('emails');
    }

    /**
     * A newsletter to six thousand readers at the SES rate is released by the
     * rate limiter over and over, so the job is bounded by time instead of by
     * attempts.
     */
    public function retryUntil(): \DateTimeInterface
    {
        return now()->addDay();
    }

    /**
     * @return array<int, object>
     */
    public function middleware(): array
    {
        return [(new RateLimited('emails'))->releaseAfter(1)];
    }

    public function handle(): void
    {
        $lock = Cache::lock("newsletter-recipient:{$this->recipientId}", 120);

        if (! $lock->get()) {
            return;
        }

        try {
            $this->send();
        } finally {
            $lock->release();
        }
    }

    /**
     * Runs on a fresh instance (see .ai/rules/jobs.md), so it goes back to the
     * row by id. A copy that was sent or skipped in the meantime keeps that.
     */
    public function failed(?Throwable $exception): void
    {
        NewsletterRecipient::query()
            ->whereKey($this->recipientId)
            ->where('status', NewsletterRecipientStatus::Queued)
            ->update(['status' => NewsletterRecipientStatus::Failed, 'updated_at' => now()]);
    }

    private function send(): void
    {
        $recipient = NewsletterRecipient::query()->with(['newsletter', 'user'])->find($this->recipientId);

        if ($recipient?->status !== NewsletterRecipientStatus::Queued) {
            return;
        }

        $user = $recipient->user;

        // The audience was resolved at fan-out; a reader may have opted out,
        // bounced or left since.
        if ($user === null || ! $user->canReceiveEmails() || ! $user->wantsMarketingEmails()) {
            $recipient->update(['status' => NewsletterRecipientStatus::Skipped]);

            return;
        }

        $sent = Mail::to($user)
            ->locale($recipient->locale)
            ->send(new NewsletterMail($recipient->newsletter, $recipient->locale, $user, $recipient));

        $recipient->update([
            'status' => NewsletterRecipientStatus::Sent,
            'sent_at' => now(),
            'ses_message_id' => self::sesMessageId($sent),
        ]);
    }

    /**
     * The id SES gave the message, which its transport writes onto the sent
     * message as `X-SES-Message-ID` and its bounce and complaint notifications
     * carry as `mail.messageId`. Null on any other mailer.
     */
    private static function sesMessageId(?SentMessage $sent): ?string
    {
        $message = $sent?->getOriginalMessage();

        if (! $message instanceof Message) {
            return null;
        }

        return $message->getHeaders()->get('X-SES-Message-ID')?->getBodyAsString();
    }
}

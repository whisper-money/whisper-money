<?php

namespace App\Services\Newsletter;

use App\Enums\NewsletterRecipientStatus;
use App\Enums\NewsletterStatus;
use App\Jobs\DispatchNewsletterJob;
use App\Jobs\SendNewsletterJob;
use App\Mail\NewsletterMail;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;
use App\Models\User;
use Carbon\CarbonInterface;
use Illuminate\Support\Collection;
use Illuminate\Support\Facades\Mail;
use InvalidArgumentException;
use LogicException;
use Throwable;

/**
 * Everything the admin panel does with a newsletter once it is written:
 * preview it, test it, count its audience, and send or schedule it.
 *
 * The lifecycle is draft → scheduled → sending → sent. Only a draft can be
 * sent or scheduled, a scheduled newsletter can only go back to draft, and
 * from `sending` on it is read-only. The move into `sending` is a conditional
 * UPDATE, so two requests, or a request and the scheduler, cannot both send
 * the same newsletter.
 */
class NewsletterService
{
    /** How many recipient rows are written per INSERT. */
    private const INSERT_CHUNK = 500;

    /**
     * How long a newsletter may sit in `sending` before its fan-out counts as
     * lost: well past the job's timeout times its tries.
     */
    private const STALLED_AFTER_MINUTES = 60;

    public function __construct(private NewsletterAudience $audience) {}

    /**
     * Claim a draft and fan it out in the background.
     *
     * @throws LogicException when the newsletter is not a draft
     *
     * @api called by the admin panel
     */
    public function sendNow(Newsletter $newsletter): void
    {
        if (! $this->claimForSending($newsletter, NewsletterStatus::Draft)) {
            throw $this->refusal(NewsletterStatus::Draft, NewsletterStatus::Sending);
        }
    }

    /**
     * Claim a scheduled newsletter for the scheduler. Returns false, rather
     * than throwing, when someone else got there first or it was unscheduled
     * in the meantime.
     */
    public function sendScheduled(Newsletter $newsletter): bool
    {
        return $this->claimForSending($newsletter, NewsletterStatus::Scheduled);
    }

    /**
     * @throws LogicException when the newsletter is not a draft
     * @throws InvalidArgumentException when `$at` is not in the future
     *
     * @api called by the admin panel
     */
    public function schedule(Newsletter $newsletter, CarbonInterface $at): void
    {
        if (! $at->isFuture()) {
            throw new InvalidArgumentException('A newsletter can only be scheduled for a time in the future.');
        }

        $this->transitionOrFail($newsletter, NewsletterStatus::Draft, NewsletterStatus::Scheduled, [
            'scheduled_at' => $at->copy()->utc(),
        ]);
    }

    /**
     * Take a scheduled newsletter back to draft, so it can be edited again.
     *
     * @throws LogicException when the newsletter is not scheduled (or the
     *                        scheduler already claimed it)
     *
     * @api called by the admin panel
     */
    public function unschedule(Newsletter $newsletter): void
    {
        $this->transitionOrFail($newsletter, NewsletterStatus::Scheduled, NewsletterStatus::Draft, [
            'scheduled_at' => null,
        ]);
    }

    /**
     * Queue the fan-out again for newsletters left in `sending` for longer
     * than a fan-out can take: the job ran out of retries, or a deploy lost
     * it. Re-running it is safe (see {@see dispatch()}). Returns how many.
     */
    public function resumeStalled(): int
    {
        $stalled = Newsletter::query()
            ->where('status', NewsletterStatus::Sending)
            ->where('updated_at', '<=', now()->subMinutes(self::STALLED_AFTER_MINUTES))
            ->get();

        $stalled->each(function (Newsletter $newsletter): void {
            $newsletter->touch();
            DispatchNewsletterJob::dispatch($newsletter);
        });

        return $stalled->count();
    }

    /**
     * Fan a claimed newsletter out: one recipient row per reader in the
     * audience as it is now, one job per row, then mark it sent. Safe to run
     * again after a crash halfway: existing rows are kept (the unique pair
     * ignores them) and a job dispatched twice sends once.
     */
    public function dispatch(Newsletter $newsletter): void
    {
        if ($newsletter->status !== NewsletterStatus::Sending) {
            return;
        }

        $this->createRecipients($newsletter);

        $newsletter->recipients()
            ->where('status', NewsletterRecipientStatus::Queued)
            ->select('id')
            ->chunkById(self::INSERT_CHUNK, fn (Collection $recipients) => $recipients
                ->each(fn (NewsletterRecipient $recipient) => SendNewsletterJob::dispatch($recipient->id)));

        $newsletter->forceFill(['status' => NewsletterStatus::Sent, 'sent_at' => now()])->save();
    }

    /**
     * Send both language versions to one address, for the admin to check
     * before sending for real. No recipient row and no marketing checks.
     * Given a user, `{name}` and the unsubscribe link are theirs.
     *
     * @api called by the admin panel
     */
    public function sendTest(Newsletter $newsletter, User|string $to): void
    {
        $user = $to instanceof User ? $to : null;

        foreach (Newsletter::LOCALES as $locale) {
            Mail::to($to)->locale($locale)->send(new NewsletterMail($newsletter, $locale, $user));
        }
    }

    /**
     * The email exactly as a reader would get it, for the admin preview.
     *
     * @api called by the admin panel
     */
    public function renderHtml(Newsletter $newsletter, string $locale, ?User $user = null): string
    {
        return (new NewsletterMail($newsletter, $locale, $user))->render();
    }

    /**
     * @return array{es: int, en: int}
     *
     * @api called by the admin panel
     */
    public function audienceCountByLocale(): array
    {
        return $this->audience->countByLocale();
    }

    /**
     * Claim the newsletter and queue its fan-out. If the job cannot be queued
     * the claim is undone, so the newsletter is not left in `sending` with
     * nothing to move it on.
     */
    private function claimForSending(Newsletter $newsletter, NewsletterStatus $from): bool
    {
        if (! $this->transition($newsletter, $from, NewsletterStatus::Sending)) {
            return false;
        }

        try {
            DispatchNewsletterJob::dispatch($newsletter);
        } catch (Throwable $exception) {
            $this->transition($newsletter, NewsletterStatus::Sending, $from);

            throw $exception;
        }

        return true;
    }

    /**
     * Move the newsletter between states with an UPDATE that only matches
     * while it is still in `$from`, so a concurrent change cannot be
     * overwritten. False when it was no longer in `$from`.
     *
     * @param  array<string, mixed>  $attributes
     */
    private function transition(Newsletter $newsletter, NewsletterStatus $from, NewsletterStatus $to, array $attributes = []): bool
    {
        $updated = Newsletter::query()
            ->whereKey($newsletter->getKey())
            ->where('status', $from)
            ->update([...$attributes, 'status' => $to, 'updated_at' => now()]);

        $newsletter->refresh();

        return $updated === 1;
    }

    /**
     * @param  array<string, mixed>  $attributes
     *
     * @throws LogicException when the newsletter is no longer in `$from`
     */
    private function transitionOrFail(Newsletter $newsletter, NewsletterStatus $from, NewsletterStatus $to, array $attributes = []): void
    {
        if (! $this->transition($newsletter, $from, $to, $attributes)) {
            throw $this->refusal($from, $to);
        }
    }

    private function refusal(NewsletterStatus $from, NewsletterStatus $to): LogicException
    {
        return new LogicException("Only a {$from->value} newsletter can become {$to->value}.");
    }

    private function createRecipients(Newsletter $newsletter): void
    {
        $this->audience->query()
            ->select(['users.id', 'users.locale'])
            ->chunkById(self::INSERT_CHUNK, function (Collection $users) use ($newsletter): void {
                $now = now();
                $model = new NewsletterRecipient;

                NewsletterRecipient::query()->insertOrIgnore($users->map(fn (User $user): array => [
                    'id' => $model->newUniqueId(),
                    'newsletter_id' => $newsletter->id,
                    'user_id' => $user->id,
                    'locale' => Newsletter::localeFor($user->locale),
                    'status' => NewsletterRecipientStatus::Queued->value,
                    'open_count' => 0,
                    'created_at' => $now,
                    'updated_at' => $now,
                ])->all());
            }, 'users.id', 'id');
    }
}

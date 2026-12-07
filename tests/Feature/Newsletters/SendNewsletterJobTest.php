<?php

use App\Enums\NewsletterRecipientStatus;
use App\Jobs\SendNewsletterJob;
use App\Mail\NewsletterMail;
use App\Models\NewsletterRecipient;
use App\Models\SuppressedEmailAddress;
use App\Models\UserSetting;
use Illuminate\Queue\Middleware\RateLimited;
use Illuminate\Support\Facades\Mail;
use Symfony\Component\Mailer\SentMessage;
use Symfony\Component\Mailer\Transport\AbstractTransport;

/**
 * A transport that stamps the header SES's transport writes, so the job can be
 * shown reading it back.
 */
function useFakeSesTransport(string $messageId): void
{
    Mail::extend('fake-ses', fn () => new class($messageId) extends AbstractTransport
    {
        public function __construct(private string $messageId)
        {
            parent::__construct();
        }

        protected function doSend(SentMessage $message): void
        {
            $message->getOriginalMessage()->getHeaders()->addTextHeader('X-SES-Message-ID', $this->messageId);
        }

        public function __toString(): string
        {
            return 'fake-ses';
        }
    });

    config(['mail.mailers.fake-ses' => ['transport' => 'fake-ses'], 'mail.default' => 'fake-ses']);
    Mail::forgetMailers();
}

it('sends the copy and stores the SES message id', function (): void {
    useFakeSesTransport('0100018c-ses-id');
    $recipient = NewsletterRecipient::factory()->create();

    (new SendNewsletterJob($recipient->id))->handle();

    expect($recipient->fresh())
        ->status->toBe(NewsletterRecipientStatus::Sent)
        ->sent_at->not->toBeNull()
        ->ses_message_id->toBe('0100018c-ses-id');
});

it('leaves the message id empty on a mailer that is not SES', function (): void {
    $recipient = NewsletterRecipient::factory()->create();

    (new SendNewsletterJob($recipient->id))->handle();

    expect($recipient->fresh())
        ->status->toBe(NewsletterRecipientStatus::Sent)
        ->ses_message_id->toBeNull();
});

it('sends once when the job runs twice', function (): void {
    Mail::fake();
    $recipient = NewsletterRecipient::factory()->create();

    (new SendNewsletterJob($recipient->id))->handle();
    (new SendNewsletterJob($recipient->id))->handle();

    Mail::assertSent(NewsletterMail::class, 1);
});

it('gives the mailable the recipient it is tracked on', function (): void {
    Mail::fake();
    $recipient = NewsletterRecipient::factory()->create(['locale' => 'es']);

    (new SendNewsletterJob($recipient->id))->handle();

    Mail::assertSent(NewsletterMail::class, fn (NewsletterMail $mail) => $mail->recipient?->is($recipient) && $mail->locale === 'es');
});

it('skips a reader who opted out after the fan-out', function (): void {
    Mail::fake();
    $recipient = NewsletterRecipient::factory()->create();
    UserSetting::factory()->for($recipient->user)->create(['notify_marketing' => false]);

    (new SendNewsletterJob($recipient->id))->handle();

    Mail::assertNothingSent();
    expect($recipient->fresh()->status)->toBe(NewsletterRecipientStatus::Skipped);
});

it('skips a reader who bounced or left after the fan-out', function (string $change): void {
    Mail::fake();
    $recipient = NewsletterRecipient::factory()->create();

    match ($change) {
        'suppressed' => SuppressedEmailAddress::factory()->create(['email' => $recipient->user->email]),
        'deleted' => $recipient->user->delete(),
    };

    (new SendNewsletterJob($recipient->id))->handle();

    Mail::assertNothingSent();
    expect($recipient->fresh()->status)->toBe(NewsletterRecipientStatus::Skipped);
})->with(['suppressed', 'deleted']);

it('does not send again a copy whose earlier run died mid-send', function (): void {
    Mail::fake();
    $recipient = NewsletterRecipient::factory()->create(['status' => NewsletterRecipientStatus::Sending]);

    (new SendNewsletterJob($recipient->id))->handle();

    Mail::assertNothingSent();
    expect($recipient->fresh()->status)->toBe(NewsletterRecipientStatus::Sending);
});

it('puts the copy back in the queue when the mailer throws, so the retry sends it', function (): void {
    $recipient = NewsletterRecipient::factory()->create();
    Mail::shouldReceive('to')->once()->andThrow(new RuntimeException('SES throttled'));

    expect(fn () => (new SendNewsletterJob($recipient->id))->handle())->toThrow(RuntimeException::class)
        ->and($recipient->fresh()->status)->toBe(NewsletterRecipientStatus::Queued);
});

it('marks the copy failed once it runs out of retries, from a fresh instance', function (NewsletterRecipientStatus $status): void {
    $recipient = NewsletterRecipient::factory()->create(['status' => $status]);

    (new SendNewsletterJob($recipient->id))->failed(new RuntimeException('SES down'));

    expect($recipient->fresh()->status)->toBe(NewsletterRecipientStatus::Failed);
})->with([NewsletterRecipientStatus::Queued, NewsletterRecipientStatus::Sending]);

it('keeps a sent copy sent when a stray failure comes in', function (): void {
    $recipient = NewsletterRecipient::factory()->sent()->create();

    (new SendNewsletterJob($recipient->id))->failed(null);

    expect($recipient->fresh()->status)->toBe(NewsletterRecipientStatus::Sent);
});

it('does nothing for a row that no longer exists', function (): void {
    Mail::fake();

    (new SendNewsletterJob('missing-id'))->handle();

    Mail::assertNothingSent();
});

it('goes out on the emails queue through the emails rate limiter', function (): void {
    $job = new SendNewsletterJob('id');

    expect($job->queue)->toBe('emails')
        ->and($job->middleware()[0])->toBeInstanceOf(RateLimited::class);
});

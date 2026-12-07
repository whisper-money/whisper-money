<?php

use App\Enums\NewsletterRecipientStatus;
use App\Enums\NewsletterStatus;
use App\Jobs\DispatchNewsletterJob;
use App\Jobs\SendNewsletterJob;
use App\Mail\NewsletterMail;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;
use App\Models\User;
use App\Models\UserSetting;
use App\Services\Newsletter\NewsletterService;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;

function newsletters(): NewsletterService
{
    return app(NewsletterService::class);
}

it('sends a draft to the audience in each reader\'s language and marks it sent', function (): void {
    Mail::fake();
    $spanish = User::factory()->create(['locale' => 'es']);
    $french = User::factory()->create(['locale' => 'fr']);
    $optedOut = User::factory()->create();
    UserSetting::factory()->for($optedOut)->create(['notify_marketing' => false]);
    $newsletter = Newsletter::factory()->create();

    newsletters()->sendNow($newsletter);

    expect($newsletter->fresh())
        ->status->toBe(NewsletterStatus::Sent)
        ->sent_at->not->toBeNull()
        ->and($newsletter->recipients()->pluck('locale', 'user_id')->all())
        ->toEqual([$spanish->id => 'es', $french->id => 'en'])
        ->and($newsletter->recipients()->pluck('status')->unique()->all())
        ->toEqual([NewsletterRecipientStatus::Sent]);

    Mail::assertSent(NewsletterMail::class, 2);
    Mail::assertSent(NewsletterMail::class, fn (NewsletterMail $mail) => $mail->hasTo($spanish->email) && $mail->locale === 'es');
    Mail::assertSent(NewsletterMail::class, fn (NewsletterMail $mail) => $mail->hasTo($french->email) && $mail->locale === 'en');
    Mail::assertNotSent(NewsletterMail::class, fn (NewsletterMail $mail) => $mail->hasTo($optedOut->email));
});

it('queues one job per recipient on the emails queue', function (): void {
    Queue::fake([SendNewsletterJob::class]);
    User::factory()->count(3)->create();
    $newsletter = Newsletter::factory()->create();

    newsletters()->sendNow($newsletter);

    Queue::assertPushedOn('emails', SendNewsletterJob::class);
    Queue::assertPushed(SendNewsletterJob::class, 3);
    expect($newsletter->recipients()->count())->toBe(3);
});

it('never sends the same newsletter twice', function (): void {
    Mail::fake();
    User::factory()->count(2)->create();
    $newsletter = Newsletter::factory()->create();

    newsletters()->sendNow($newsletter);

    expect(fn () => newsletters()->sendNow($newsletter))->toThrow(LogicException::class);

    // A fan-out retried after a crash finds the rows already there.
    $newsletter->forceFill(['status' => NewsletterStatus::Sending])->save();
    newsletters()->dispatch($newsletter);

    Mail::assertSent(NewsletterMail::class, 2);
    expect($newsletter->recipients()->count())->toBe(2);
});

it('undoes the claim when the fan-out cannot be queued', function (): void {
    Queue::shouldReceive('connection')->andThrow(new RuntimeException('queue down'));
    $newsletter = Newsletter::factory()->create();

    expect(fn () => newsletters()->sendNow($newsletter))->toThrow(RuntimeException::class)
        ->and($newsletter->fresh()->status)->toBe(NewsletterStatus::Draft);
});

it('resumes a fan-out stalled in sending, and leaves a recent one alone', function (): void {
    Queue::fake();
    $stalled = Newsletter::factory()->sending()->create();
    Newsletter::query()->whereKey($stalled->id)->update(['updated_at' => now()->subHours(2)]);
    Newsletter::factory()->sending()->create();

    expect(newsletters()->resumeStalled())->toBe(1);

    Queue::assertPushed(DispatchNewsletterJob::class, 1);
    Queue::assertPushed(DispatchNewsletterJob::class, fn (DispatchNewsletterJob $job) => $job->newsletter->is($stalled));
});

it('resolves the audience when it sends, not when it is scheduled', function (): void {
    Mail::fake();
    $newsletter = Newsletter::factory()->create();
    newsletters()->schedule($newsletter, now()->addHour());
    $lateSignup = User::factory()->create();

    $this->travel(2)->hours();
    $this->artisan('newsletters:send-scheduled')->assertSuccessful();

    Mail::assertSent(NewsletterMail::class, fn (NewsletterMail $mail) => $mail->hasTo($lateSignup->email));
});

it('schedules a draft in UTC and unschedules it back to draft', function (): void {
    $newsletter = Newsletter::factory()->create();
    $madrid = now('Europe/Madrid')->addDay()->setTime(9, 0);

    newsletters()->schedule($newsletter, $madrid);

    expect($newsletter->status)->toBe(NewsletterStatus::Scheduled)
        ->and($newsletter->scheduled_at->equalTo($madrid))->toBeTrue()
        ->and($newsletter->getRawOriginal('scheduled_at'))->toBe($madrid->copy()->utc()->format('Y-m-d H:i:s'));

    newsletters()->unschedule($newsletter);

    expect($newsletter->status)->toBe(NewsletterStatus::Draft)
        ->and($newsletter->scheduled_at)->toBeNull();
});

it('refuses to schedule in the past', function (): void {
    expect(fn () => newsletters()->schedule(Newsletter::factory()->create(), now()->subMinute()))
        ->toThrow(InvalidArgumentException::class);
});

it('only lets a draft be scheduled or sent', function (string $state): void {
    Queue::fake();
    $newsletter = Newsletter::factory()->{$state}()->create();

    expect(fn () => newsletters()->sendNow($newsletter))->toThrow(LogicException::class)
        ->and(fn () => newsletters()->schedule($newsletter, now()->addDay()))->toThrow(LogicException::class);

    Queue::assertNotPushed(DispatchNewsletterJob::class);
})->with(['scheduled', 'sending', 'sent']);

it('only unschedules a scheduled newsletter', function (string $state): void {
    $newsletter = Newsletter::factory()->{$state}()->create();

    expect(fn () => newsletters()->unschedule($newsletter))->toThrow(LogicException::class);
})->with(['sending', 'sent']);

it('refuses to unschedule a draft', function (): void {
    expect(fn () => newsletters()->unschedule(Newsletter::factory()->create()))->toThrow(LogicException::class);
});

it('sends a test of both versions without recipient rows or marketing checks', function (): void {
    Mail::fake();
    $admin = User::factory()->create(['name' => 'Admin']);
    UserSetting::factory()->for($admin)->create(['notify_marketing' => false]);
    $newsletter = Newsletter::factory()->create();

    newsletters()->sendTest($newsletter, $admin);
    newsletters()->sendTest($newsletter, 'someone@example.com');

    Mail::assertSent(NewsletterMail::class, 4);
    foreach (['es', 'en'] as $locale) {
        Mail::assertSent(NewsletterMail::class, fn (NewsletterMail $mail) => $mail->hasTo($admin->email) && $mail->locale === $locale && $mail->user?->is($admin));
        Mail::assertSent(NewsletterMail::class, fn (NewsletterMail $mail) => $mail->hasTo('someone@example.com') && $mail->locale === $locale && $mail->user === null);
    }
    expect(NewsletterRecipient::query()->count())->toBe(0)
        ->and($newsletter->fresh()->status)->toBe(NewsletterStatus::Draft);
});

it('exposes the audience count per language', function (): void {
    User::factory()->create(['locale' => 'es']);
    User::factory()->create(['locale' => 'fr']);

    expect(newsletters()->audienceCountByLocale())->toBe(['es' => 1, 'en' => 1]);
});

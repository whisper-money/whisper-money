<?php

use App\Enums\NewsletterStatus;
use App\Jobs\DispatchNewsletterJob;
use App\Models\Newsletter;
use Illuminate\Console\Scheduling\Schedule;
use Illuminate\Support\Facades\Queue;

it('sends only the scheduled newsletters that are due', function (): void {
    Queue::fake();
    $due = Newsletter::factory()->scheduled(now()->subMinute())->create();
    $later = Newsletter::factory()->scheduled(now()->addHour())->create();
    $draft = Newsletter::factory()->create();
    $sent = Newsletter::factory()->sent()->create(['scheduled_at' => now()->subDay()]);

    $this->artisan('newsletters:send-scheduled')->assertSuccessful();

    Queue::assertPushed(DispatchNewsletterJob::class, 1);
    Queue::assertPushed(DispatchNewsletterJob::class, fn (DispatchNewsletterJob $job) => $job->newsletter->is($due));
    expect($due->fresh()->status)->toBe(NewsletterStatus::Sending)
        ->and($later->fresh()->status)->toBe(NewsletterStatus::Scheduled)
        ->and($draft->fresh()->status)->toBe(NewsletterStatus::Draft)
        ->and($sent->fresh()->status)->toBe(NewsletterStatus::Sent);
});

it('does not send a due newsletter twice when it runs again', function (): void {
    Queue::fake();
    Newsletter::factory()->scheduled(now()->subMinute())->create();

    $this->artisan('newsletters:send-scheduled')->assertSuccessful();
    $this->artisan('newsletters:send-scheduled')->assertSuccessful();

    Queue::assertPushed(DispatchNewsletterJob::class, 1);
});

it('runs every minute without overlapping', function (): void {
    $event = collect(app(Schedule::class)->events())
        ->first(fn ($event) => str_contains($event->command, 'newsletters:send-scheduled'));

    expect($event)->not->toBeNull()
        ->and($event->expression)->toBe('* * * * *')
        ->and($event->withoutOverlapping)->toBeTrue();
});

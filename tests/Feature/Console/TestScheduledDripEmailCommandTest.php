<?php

use App\Enums\DripEmailType;
use App\Jobs\Drip\SendFeedbackEmailJob;
use App\Jobs\Drip\SendImportHelpEmailJob;
use App\Jobs\Drip\SendOnboardingReminderEmailJob;
use App\Jobs\Drip\SendPromoCodeEmailJob;
use App\Jobs\Drip\SendWelcomeEmailJob;
use App\Models\User;
use App\Models\UserMailLog;
use Illuminate\Support\Facades\Queue;

use function Pest\Laravel\artisan;

/*
 * `email:test-scheduled-drip {email} {--force}`: queues the onboarding drip
 * for one user on its real delays, to try the campaign by hand.
 */

beforeEach(function () {
    Queue::fake();
    $this->freezeTime();
});

it('queues the five drip emails for the user on their delays', function () {
    $user = User::factory()->create(['email' => 'drip@example.test']);

    artisan('email:test-scheduled-drip', ['email' => 'drip@example.test'])
        ->expectsOutput("Scheduling drip emails for user 'drip@example.test'...")
        ->expectsOutput('Drip emails have been scheduled successfully!')
        ->expectsTable(['Email Type', 'Scheduled For'], [
            ['Welcome', now()->addMinutes(30)->format('Y-m-d H:i:s')],
            ['Onboarding Reminder', now()->addDay()->format('Y-m-d H:i:s')],
            ['Promo Code', now()->addDay()->format('Y-m-d H:i:s')],
            ['Import Help', now()->addDay()->format('Y-m-d H:i:s')],
            ['Feedback', now()->addDays(5)->format('Y-m-d H:i:s')],
        ])
        ->assertSuccessful();

    $delays = [
        SendWelcomeEmailJob::class => now()->addMinutes(30),
        SendOnboardingReminderEmailJob::class => now()->addDay(),
        SendPromoCodeEmailJob::class => now()->addDay(),
        SendImportHelpEmailJob::class => now()->addDay(),
        SendFeedbackEmailJob::class => now()->addDays(5),
    ];

    foreach ($delays as $job => $at) {
        Queue::assertPushed($job, fn ($pushed) => $pushed->user->is($user) && $pushed->delay->equalTo($at));
    }

    Queue::assertCount(5);
});

it('fails for an email no user has', function () {
    artisan('email:test-scheduled-drip', ['email' => 'nobody@example.test'])
        ->expectsOutput("User with email 'nobody@example.test' not found.")
        ->assertFailed();

    Queue::assertNothingPushed();
});

it('keeps the user\'s mail logs without --force', function () {
    $user = User::factory()->create(['email' => 'drip@example.test']);
    UserMailLog::factory()->create(['user_id' => $user->id, 'email_type' => DripEmailType::Welcome]);

    artisan('email:test-scheduled-drip', ['email' => 'drip@example.test'])
        ->doesntExpectOutputToContain('Deleted')
        ->assertSuccessful();

    expect(UserMailLog::query()->where('user_id', $user->id)->count())->toBe(1);
});

it('deletes only the onboarding drip mail logs with --force', function () {
    $user = User::factory()->create(['email' => 'drip@example.test']);
    $other = User::factory()->create();

    foreach ([DripEmailType::Welcome, DripEmailType::PromoCode, DripEmailType::Feedback] as $type) {
        UserMailLog::factory()->create(['user_id' => $user->id, 'email_type' => $type]);
    }
    $kept = UserMailLog::factory()->create(['user_id' => $user->id, 'email_type' => DripEmailType::MonthlySummary]);
    UserMailLog::factory()->create(['user_id' => $other->id, 'email_type' => DripEmailType::Welcome]);

    artisan('email:test-scheduled-drip', ['email' => 'drip@example.test', '--force' => true])
        ->expectsOutput("Deleted 3 mail log(s) for user 'drip@example.test'.")
        ->assertSuccessful();

    expect(UserMailLog::query()->where('user_id', $user->id)->pluck('id')->all())->toBe([$kept->id])
        ->and(UserMailLog::query()->where('user_id', $other->id)->count())->toBe(1);

    Queue::assertCount(5);
});

it('says nothing about deleting with --force when there was nothing to delete', function () {
    User::factory()->create(['email' => 'drip@example.test']);

    artisan('email:test-scheduled-drip', ['email' => 'drip@example.test', '--force' => true])
        ->doesntExpectOutputToContain('Deleted')
        ->assertSuccessful();
});

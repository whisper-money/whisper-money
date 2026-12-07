<?php

use App\Enums\NewsletterStatus;
use App\Jobs\DispatchNewsletterJob;
use App\Mail\NewsletterMail;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;
use App\Models\User;
use App\Services\Newsletter\NewsletterService;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;

beforeEach(function (): void {
    config(['app.admin_email' => 'admin@whisper.test']);
    $this->admin = User::factory()->create(['email' => 'admin@whisper.test', 'name' => 'Ada']);
});

test('the preview renders the unsaved draft in both languages with the real layout and no live unsubscribe link', function (): void {
    $this->actingAs($this->admin)
        ->postJson('/admin/newsletters/preview', [
            'subject_es' => 'Asunto',
            'body_es' => "Hola {name},\n\n**Nuevo**",
            'body_en' => '',
            'sender' => 'hi',
        ])
        ->assertOk()
        ->assertJsonStructure(['es', 'en'])
        // Rendered for no reader: a click in the frame must not reach the
        // admin's own one-click unsubscribe link.
        ->assertJsonPath('es', fn (string $html) => str_contains($html, 'Hola,')
            && ! str_contains($html, 'unsubscribe/marketing')
            && str_contains($html, '>Nuevo</strong>')
            && str_contains($html, '<html'));
});

test('the preview refuses an unknown sender', function (): void {
    $this->actingAs($this->admin)
        ->postJson('/admin/newsletters/preview', ['sender' => 'ceo'])
        ->assertUnprocessable()
        ->assertJsonValidationErrors('sender');
});

test('a test send goes to the admin in both languages', function (): void {
    Mail::fake();
    User::factory()->count(2)->create();
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/test")
        ->assertSessionHas('success');

    Mail::assertSent(NewsletterMail::class, 2);
    Mail::assertSent(NewsletterMail::class, fn (NewsletterMail $mail) => $mail->hasTo('admin@whisper.test') && $mail->locale === 'es');
    Mail::assertSent(NewsletterMail::class, fn (NewsletterMail $mail) => $mail->hasTo('admin@whisper.test') && $mail->locale === 'en');
    expect($newsletter->recipients()->count())->toBe(0);
});

test('send now hands the draft to the service', function (): void {
    Queue::fake([DispatchNewsletterJob::class]);
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/send", ['when' => 'now', 'confirmation' => 'send'])
        ->assertRedirect("/admin/newsletters/{$newsletter->id}")
        ->assertSessionHas('success');

    expect($newsletter->fresh()->status)->toBe(NewsletterStatus::Sending);
    Queue::assertPushed(DispatchNewsletterJob::class);
});

test('nothing goes out without the confirmation word', function (?string $confirmation): void {
    Queue::fake();
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/send", ['when' => 'now', 'confirmation' => $confirmation])
        ->assertSessionHasErrors('confirmation');

    expect($newsletter->fresh()->status)->toBe(NewsletterStatus::Draft);
    Queue::assertNothingPushed();
})->with([null, 'yes', '5']);

test('the confirmation word follows the admin\'s language', function (): void {
    Queue::fake();
    $this->admin->update(['locale' => 'es']);
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/send", ['when' => 'now', 'confirmation' => 'ENVIAR'])
        ->assertSessionHasNoErrors();

    expect($newsletter->fresh()->status)->toBe(NewsletterStatus::Sending);
});

test('a schedule is read as Madrid time and stored in UTC', function (): void {
    Carbon::setTestNow('2026-12-07 10:00:00');
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/send", [
            'when' => 'later',
            'scheduled_at' => '2026-12-08T09:30',
            'confirmation' => 'SEND',
        ])
        ->assertSessionHasNoErrors();

    $newsletter->refresh();

    // Madrid is UTC+1 in December.
    expect($newsletter->status)->toBe(NewsletterStatus::Scheduled)
        ->and(DB::table('newsletters')->value('scheduled_at'))->toBe('2026-12-08 08:30:00');
});

test('a schedule must be in the future, in Madrid time', function (string $at): void {
    // 10:00 UTC is 11:00 in Madrid: 10:30 Madrid is already past.
    Carbon::setTestNow('2026-12-07 10:00:00');
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/send", [
            'when' => 'later',
            'scheduled_at' => $at,
            'confirmation' => 'SEND',
        ])
        ->assertSessionHasErrors('scheduled_at');

    expect($newsletter->fresh()->status)->toBe(NewsletterStatus::Draft);
})->with(['2026-12-07T10:30', '2026-12-07T11:00', '2026-12-01T12:00', 'tomorrow', '']);

test('a time skipped by the change to summer time is refused, not shifted', function (): void {
    Carbon::setTestNow('2027-03-01 10:00:00');
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/send", [
            'when' => 'later',
            // Madrid goes from 02:00 straight to 03:00 on 28 March 2027.
            'scheduled_at' => '2027-03-28T02:30',
            'confirmation' => 'SEND',
        ])
        ->assertSessionHasErrors('scheduled_at');

    expect($newsletter->fresh()->status)->toBe(NewsletterStatus::Draft);
});

test('a failing mailer on a test send comes back as a message', function (): void {
    $newsletter = Newsletter::factory()->create();
    $this->mock(NewsletterService::class)
        ->shouldReceive('sendTest')
        ->once()
        ->andThrow(new RuntimeException('SES said no'));

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/test")
        ->assertSessionHas('error', 'Could not send the test: SES said no');
});

test('sending something that is no longer a draft is refused with a message', function (): void {
    $newsletter = Newsletter::factory()->sent()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/send", ['when' => 'now', 'confirmation' => 'SEND'])
        ->assertSessionHas('error');

    expect($newsletter->fresh()->status)->toBe(NewsletterStatus::Sent);
});

test('a refusal from the service on schedule becomes a field error', function (): void {
    $newsletter = Newsletter::factory()->create();
    $this->mock(NewsletterService::class)
        ->shouldReceive('schedule')
        ->once()
        ->andThrow(new InvalidArgumentException('past'));

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/send", [
            'when' => 'later',
            'scheduled_at' => now('Europe/Madrid')->addDay()->format('Y-m-d\TH:i'),
            'confirmation' => 'SEND',
        ])
        ->assertSessionHasErrors('scheduled_at');
});

test('the admin unschedules a scheduled newsletter back to draft', function (): void {
    $newsletter = Newsletter::factory()->scheduled()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/unschedule")
        ->assertSessionHas('success');

    expect($newsletter->fresh())
        ->status->toBe(NewsletterStatus::Draft)
        ->scheduled_at->toBeNull();
});

test('unscheduling one that is already going out is refused with a message', function (): void {
    $newsletter = Newsletter::factory()->sending()->create();

    $this->actingAs($this->admin)
        ->post("/admin/newsletters/{$newsletter->id}/unschedule")
        ->assertSessionHas('error');

    expect($newsletter->fresh()->status)->toBe(NewsletterStatus::Sending);
});

test('stats add up per language and overall from one grouped query', function (): void {
    $newsletter = Newsletter::factory()->sent()->create();
    $other = Newsletter::factory()->sent()->create();
    NewsletterRecipient::factory()->for($other)->sent()->count(2)->create(['opened_at' => now()]);

    NewsletterRecipient::factory()->for($newsletter)->sent()->count(2)->create(['locale' => 'es', 'opened_at' => now()]);
    NewsletterRecipient::factory()->for($newsletter)->sent()->create(['locale' => 'es', 'unsubscribed_at' => now()]);
    NewsletterRecipient::factory()->for($newsletter)->sent()->create(['locale' => 'es']);
    NewsletterRecipient::factory()->for($newsletter)->sent()->create(['locale' => 'en', 'opened_at' => now()]);
    NewsletterRecipient::factory()->for($newsletter)->sent()->create(['locale' => 'en', 'bounced_at' => now()]);
    NewsletterRecipient::factory()->for($newsletter)->failed()->create(['locale' => 'en']);
    NewsletterRecipient::factory()->for($newsletter)->skipped()->create(['locale' => 'en']);
    NewsletterRecipient::factory()->for($newsletter)->create(['locale' => 'en']);

    DB::enableQueryLog();

    $response = $this->actingAs($this->admin)->get("/admin/newsletters/{$newsletter->id}");

    $recipientQueries = collect(DB::getQueryLog())
        ->filter(fn (array $query) => str_contains($query['query'], 'newsletter_recipients'));

    $response->assertInertia(fn ($page) => $page
        ->where('stats.es', [
            'recipients' => 4, 'queued' => 0, 'sending' => 0, 'sent' => 4, 'skipped' => 0, 'failed' => 0,
            'opened' => 2, 'open_rate' => 0.5, 'bounced' => 0, 'unsubscribed' => 1,
        ])
        ->where('stats.en', [
            'recipients' => 5, 'queued' => 1, 'sending' => 0, 'sent' => 2, 'skipped' => 1, 'failed' => 1,
            'opened' => 1, 'open_rate' => 0.5, 'bounced' => 1, 'unsubscribed' => 0,
        ])
        ->where('stats.total.recipients', 9)
        ->where('stats.total.sent', 6)
        ->where('stats.total.opened', 3)
        ->where('stats.total.open_rate', 0.5)
    );
    expect($recipientQueries)->toHaveCount(1);
});

test('a newsletter still going out has stats with no open rate before anything is sent', function (): void {
    $newsletter = Newsletter::factory()->sending()->create();
    NewsletterRecipient::factory()->for($newsletter)->count(2)->create();

    $this->actingAs($this->admin)
        ->get("/admin/newsletters/{$newsletter->id}")
        ->assertInertia(fn ($page) => $page
            ->where('stats.total.queued', 2)
            ->where('stats.total.open_rate', null)
        );
});

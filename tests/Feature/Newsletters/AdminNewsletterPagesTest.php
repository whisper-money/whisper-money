<?php

use App\Enums\NewsletterStatus;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;
use App\Models\User;

beforeEach(function (): void {
    config(['app.admin_email' => 'admin@whisper.test']);
    $this->admin = User::factory()->create(['email' => 'admin@whisper.test', 'name' => 'Ada']);
});

/**
 * @return array<string, string>
 */
function newsletterInput(array $overrides = []): array
{
    return [
        'subject_es' => 'Novedades',
        'subject_en' => 'News',
        'preheader_es' => 'Lo nuevo',
        'preheader_en' => 'What is new',
        'body_es' => "Hola {name},\n\nAlgo **nuevo**.",
        'body_en' => "Hi {name},\n\nSomething **new**.",
        'sender' => 'victor',
        ...$overrides,
    ];
}

test('a non-admin gets a 404 on every newsletter route', function (string $method, string $uri): void {
    $newsletter = Newsletter::factory()->create();

    $this->actingAs(User::factory()->create())
        ->json($method, str_replace('{id}', $newsletter->id, $uri))
        ->assertNotFound();
})->with([
    ['GET', '/admin/newsletters'],
    ['GET', '/admin/newsletters/create'],
    ['POST', '/admin/newsletters'],
    ['POST', '/admin/newsletters/preview'],
    ['GET', '/admin/newsletters/{id}'],
    ['PUT', '/admin/newsletters/{id}'],
    ['DELETE', '/admin/newsletters/{id}'],
    ['POST', '/admin/newsletters/{id}/test'],
    ['POST', '/admin/newsletters/{id}/send'],
    ['POST', '/admin/newsletters/{id}/unschedule'],
]);

test('the list shows every newsletter, newest first, with counts for the sent ones', function (): void {
    $draft = Newsletter::factory()->create(['created_at' => now()->subDays(2)]);
    $sent = Newsletter::factory()->sent()->create(['created_at' => now()->subDay()]);
    NewsletterRecipient::factory()->for($sent)->sent()->count(3)->create();
    NewsletterRecipient::factory()->for($sent)->sent()->create(['opened_at' => now()]);
    NewsletterRecipient::factory()->for($sent)->failed()->create();

    $this->actingAs($this->admin)
        ->get('/admin/newsletters')
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('admin/newsletters/index')
            ->has('newsletters', 2)
            ->where('newsletters.0.id', $sent->id)
            ->where('newsletters.0.status', 'sent')
            ->where('newsletters.0.recipients_count', 5)
            ->where('newsletters.0.sent_count', 4)
            ->where('newsletters.0.opened_count', 1)
            ->where('newsletters.0.sender_label', 'Álvaro y Víctor <hi@whisper.money>')
            ->where('newsletters.1.id', $draft->id)
            ->where('newsletters.1.recipients_count', 0)
        );
});

test('the editor offers the configured senders, the default first', function (): void {
    $this->actingAs($this->admin)
        ->get('/admin/newsletters/create')
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('admin/newsletters/edit')
            ->where('newsletter', null)
            ->where('defaultSender', 'hi')
            ->where('timezone', 'Europe/Madrid')
            ->where('senders.0', ['key' => 'hi', 'label' => 'Álvaro y Víctor <hi@whisper.money>'])
            ->has('senders', 4)
            ->missing('audience')
        );
});

test('the audience is counted per language only when asked for', function (): void {
    User::factory()->create(['locale' => 'es']);
    User::factory()->count(2)->create(['locale' => 'fr']);
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->get("/admin/newsletters/{$newsletter->id}")
        ->assertInertia(fn ($page) => $page
            ->missing('audience')
            ->reloadOnly('audience', fn ($reload) => $reload
                // The admin is a reader too, in English.
                ->where('audience', ['es' => 1, 'en' => 3])
            )
        );
});

test('the admin creates a draft', function (): void {
    $this->actingAs($this->admin)
        ->post('/admin/newsletters', newsletterInput())
        ->assertRedirect()
        ->assertSessionHasNoErrors();

    $newsletter = Newsletter::query()->sole();

    expect($newsletter)
        ->status->toBe(NewsletterStatus::Draft)
        ->subject_en->toBe('News')
        ->sender->toBe('victor');
});

test('a draft needs both subjects and bodies and a known sender', function (): void {
    $this->actingAs($this->admin)
        ->post('/admin/newsletters', newsletterInput([
            'subject_es' => '',
            'body_en' => '',
            'sender' => 'ceo',
        ]))
        ->assertSessionHasErrors(['subject_es', 'body_en', 'sender']);

    expect(Newsletter::query()->count())->toBe(0);
});

test('a preheader is optional', function (): void {
    $this->actingAs($this->admin)
        ->post('/admin/newsletters', newsletterInput(['preheader_es' => null, 'preheader_en' => null]))
        ->assertSessionHasNoErrors();

    expect(Newsletter::query()->sole()->preheader_es)->toBeNull();
});

test('the admin edits a draft', function (): void {
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->from("/admin/newsletters/{$newsletter->id}")
        ->put("/admin/newsletters/{$newsletter->id}", newsletterInput(['subject_en' => 'Edited']))
        ->assertRedirect("/admin/newsletters/{$newsletter->id}")
        ->assertSessionHas('success');

    expect($newsletter->fresh()->subject_en)->toBe('Edited');
});

test('only a draft can be edited or deleted', function (string $state): void {
    $newsletter = Newsletter::factory()->{$state}()->create(['subject_en' => 'Original']);

    $this->actingAs($this->admin)
        ->put("/admin/newsletters/{$newsletter->id}", newsletterInput(['subject_en' => 'Edited']))
        ->assertSessionHas('error');

    $this->actingAs($this->admin)
        ->delete("/admin/newsletters/{$newsletter->id}")
        ->assertSessionHas('error');

    expect($newsletter->fresh())->not->toBeNull()
        ->subject_en->toBe('Original');
})->with(['scheduled', 'sending', 'sent']);

test('the admin deletes a draft', function (): void {
    $newsletter = Newsletter::factory()->create();

    $this->actingAs($this->admin)
        ->delete("/admin/newsletters/{$newsletter->id}")
        ->assertRedirect('/admin/newsletters');

    expect($newsletter->fresh())->toBeNull();
});

test('a draft opens in the editor and anything else read-only', function (string $state, string $component): void {
    $newsletter = ($state === 'draft' ? Newsletter::factory() : Newsletter::factory()->{$state}())->create();

    $this->actingAs($this->admin)
        ->get("/admin/newsletters/{$newsletter->id}")
        ->assertOk()
        ->assertInertia(fn ($page) => $page->component($component));
})->with([
    ['draft', 'admin/newsletters/edit'],
    ['scheduled', 'admin/newsletters/show'],
    ['sending', 'admin/newsletters/show'],
    ['sent', 'admin/newsletters/show'],
]);

test('a scheduled newsletter shows both rendered versions, with no live unsubscribe link, and no stats yet', function (): void {
    $newsletter = Newsletter::factory()->scheduled()->create();

    $this->actingAs($this->admin)
        ->get("/admin/newsletters/{$newsletter->id}")
        ->assertInertia(fn ($page) => $page
            ->where('stats', null)
            ->where('previews.es', fn (string $html) => str_contains($html, 'Hola,') && ! str_contains($html, 'unsubscribe/marketing'))
            ->where('previews.en', fn (string $html) => str_contains($html, 'Hi,') && ! str_contains($html, 'unsubscribe/marketing'))
        );
});

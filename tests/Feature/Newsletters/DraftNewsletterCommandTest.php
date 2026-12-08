<?php

use App\Enums\NewsletterStatus;
use App\Jobs\DispatchNewsletterJob;
use App\Models\Newsletter;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;

/**
 * @param  array<string, mixed>  $content
 */
function newsletterJsonFile(array $content): string
{
    $path = tempnam(sys_get_temp_dir(), 'newsletter');
    file_put_contents($path, json_encode($content));

    return $path;
}

/**
 * @return array<string, string>
 */
function draftContent(array $overrides = []): array
{
    return [
        'subject_es' => 'Tu presupuesto falla por esto',
        'subject_en' => 'This is why your budget fails',
        'preheader_es' => 'Por qué ocurre',
        'preheader_en' => 'Why it happens',
        'body_es' => "Hola {name},\n\n**Más de 400 de diferencia.**",
        'body_en' => "Hi {name},\n\n**More than \$400 off.**",
        ...$overrides,
    ];
}

it('creates a draft with the default sender, and sends nothing', function (): void {
    Queue::fake();
    Mail::fake();

    $this->artisan('newsletters:draft', ['path' => newsletterJsonFile(draftContent())])
        ->expectsOutputToContain('Created draft')
        ->assertSuccessful();

    $newsletter = Newsletter::query()->sole();

    expect($newsletter->status)->toBe(NewsletterStatus::Draft)
        ->and($newsletter->sender)->toBe('hi')
        ->and($newsletter->subject_es)->toBe('Tu presupuesto falla por esto')
        ->and($newsletter->body_en)->toBe("Hi {name},\n\n**More than \$400 off.**")
        ->and($newsletter->scheduled_at)->toBeNull();

    Queue::assertNotPushed(DispatchNewsletterJob::class);
    Mail::assertNothingOutgoing();
});

it('takes a sender from the closed list', function (): void {
    $this->artisan('newsletters:draft', ['path' => newsletterJsonFile(draftContent(['sender' => 'victor']))])
        ->assertSuccessful();

    expect(Newsletter::query()->sole()->sender)->toBe('victor');
});

it('rejects invalid content and saves nothing', function (array $content, string $error): void {
    $this->artisan('newsletters:draft', ['path' => newsletterJsonFile($content)])
        ->expectsOutputToContain($error)
        ->assertFailed();

    expect(Newsletter::query()->count())->toBe(0);
})->with([
    'missing English body' => [fn () => draftContent(['body_en' => null]), 'body en'],
    'unknown sender' => [fn () => draftContent(['sender' => 'ceo']), 'sender'],
    'a list, not an object' => [[1, 2], 'must be an object'],
]);

it('rejects a file that is not JSON', function (): void {
    $path = tempnam(sys_get_temp_dir(), 'newsletter');
    file_put_contents($path, 'not json');

    $this->artisan('newsletters:draft', ['path' => $path])
        ->expectsOutputToContain('Invalid JSON')
        ->assertFailed();
});

it('updates an existing draft', function (): void {
    $draft = Newsletter::factory()->create();

    $this->artisan('newsletters:draft', [
        'path' => newsletterJsonFile(draftContent(['subject_es' => 'Nuevo asunto'])),
        '--id' => $draft->id,
    ])->expectsOutputToContain('Updated draft')->assertSuccessful();

    expect($draft->fresh()->subject_es)->toBe('Nuevo asunto')
        ->and(Newsletter::query()->count())->toBe(1);
});

it('never touches a newsletter that is no longer a draft', function (string $state): void {
    $newsletter = Newsletter::factory()->{$state}()->create();
    $subject = $newsletter->subject_es;

    $this->artisan('newsletters:draft', [
        'path' => newsletterJsonFile(draftContent(['subject_es' => 'Cambiado'])),
        '--id' => $newsletter->id,
    ])->expectsOutputToContain('Only an existing draft can be updated.')->assertFailed();

    expect($newsletter->fresh()->subject_es)->toBe($subject);
})->with(['scheduled', 'sending', 'sent']);

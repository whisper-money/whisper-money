<?php

use App\Mail\NewsletterMail;
use App\Models\Newsletter;
use App\Models\User;
use App\Services\Newsletter\NewsletterService;

it('maps only Spanish readers to the Spanish version', function (?string $userLocale, string $expected): void {
    expect(Newsletter::localeFor($userLocale))->toBe($expected);
})->with([
    ['es', 'es'],
    ['en', 'en'],
    ['fr', 'en'],
    [null, 'en'],
    ['de', 'en'],
]);

it('renders the Markdown body inside the mail layout with the hidden preheader first', function (): void {
    $newsletter = Newsletter::factory()->create([
        'preheader_en' => 'A peek inside',
        'body_en' => "# Big news\n\nHi {name}, we shipped **budgets**.\n\n![Budgets](https://whisper.money/budgets.png)",
    ]);

    $html = app(NewsletterService::class)->renderHtml($newsletter, 'en', User::factory()->create(['name' => 'Ana']));

    expect($html)
        ->toContain('<h1')
        ->toContain('Big news')
        ->toMatch('/Hi Ana, we shipped <strong[^>]*>budgets<\/strong>\./')
        ->toContain('src="https://whisper.money/budgets.png"')
        ->toContain('A peek inside')
        ->toContain('Stop receiving news and offers')
        ->and(strpos($html, 'A peek inside'))->toBeLessThan(strpos($html, 'whisper_money_e.png'));
});

it('renders the Spanish version in Spanish, layout strings included', function (): void {
    $newsletter = Newsletter::factory()->create(['body_es' => 'Hola {name}, cuerpo en español.']);

    $html = app(NewsletterService::class)->renderHtml($newsletter, 'es', User::factory()->create(['name' => 'Ana']));

    expect($html)
        ->toContain('Hola Ana, cuerpo en español.')
        ->toContain(__('All rights reserved.', locale: 'es'))
        ->not->toContain('All rights reserved.');
});

it('escapes a name that tries to inject Markdown or HTML', function (): void {
    $newsletter = Newsletter::factory()->create(['body_en' => 'Hi {name}!']);
    $user = User::factory()->create(['name' => '<script>x</script> *[click](https://evil.test)*']);

    $html = app(NewsletterService::class)->renderHtml($newsletter, 'en', $user);

    expect($html)
        ->not->toContain('<script>x')
        ->not->toContain('href="https://evil.test"')
        ->not->toContain('<em>')
        ->toContain('&lt;script&gt;x&lt;/script&gt; *[click](https://evil.test)*');
});

it('drops the placeholder naturally when the reader has no name', function (string $body, string $expected): void {
    $newsletter = Newsletter::factory()->create(['body_en' => $body, 'subject_en' => 'News for you, {name}']);

    $mail = new NewsletterMail($newsletter, 'en', User::factory()->create(['name' => '  ']));

    expect($mail->render())->toContain($expected);
    $mail->assertHasSubject('News for you');
})->with([
    ['Hi {name}, welcome back.', 'Hi, welcome back.'],
    ['Thanks, {name}.', 'Thanks.'],
    ['{name}, look at this.', 'look at this.'],
    ['Thanks, **{name}**.', 'Thanks.'],
]);

it('puts the name in the subject and preheader as plain text', function (): void {
    $newsletter = Newsletter::factory()->create(['subject_en' => 'For you, {name}', 'preheader_en' => 'Psst {name}']);

    $mail = new NewsletterMail($newsletter, 'en', User::factory()->create(['name' => 'Tom & <Jerry>']));

    $mail->assertHasSubject('For you, Tom & <Jerry>');
    expect($mail->render())->toContain('Psst Tom &amp; &lt;Jerry&gt;');
});

it('sends from the chosen sender and replies to it', function (string $sender, string $from, string $replyTo): void {
    $mail = new NewsletterMail(Newsletter::factory()->create(['sender' => $sender]), 'en');

    $mail->assertFrom($from)->assertHasReplyTo($replyTo);
})->with([
    ['hi', 'hi@whisper.money', 'hi@whisper.money'],
    ['victor', 'victor@whisper.money', 'victor@whisper.money'],
    ['alvaro', 'alvaro@whisper.money', 'alvaro@whisper.money'],
    ['no_reply', 'no-reply@whisper.money', 'hi@whisper.money'],
]);

it('lists the configured senders', function (): void {
    expect(Newsletter::senderKeys())->toBe(['hi', 'no_reply', 'victor', 'alvaro']);
});

it('carries the one-click unsubscribe headers for a real reader only', function (): void {
    $newsletter = Newsletter::factory()->create();

    $withUser = (new NewsletterMail($newsletter, 'en', User::factory()->create()))->headers();
    $preview = (new NewsletterMail($newsletter, 'en'))->headers();

    expect($withUser->text)->toHaveKeys(['List-Unsubscribe', 'List-Unsubscribe-Post'])
        ->and($preview->text)->toBe([]);
});

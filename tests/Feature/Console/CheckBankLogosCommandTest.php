<?php

use App\Mail\BrokenBankLogosReportEmail;
use App\Models\Bank;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;

use function Pest\Laravel\artisan;

test('command clears broken logos and emails admin report', function () {
    Mail::fake();

    config(['app.admin_email' => 'admin@example.com']);

    $validBank = Bank::factory()->create([
        'name' => 'Valid Bank',
        'logo' => 'https://cdn-logos.gocardless.com/ais/VALID_BANK.png',
    ]);

    $brokenBank = Bank::factory()->create([
        'name' => 'Broken Bank',
        'logo' => 'https://enablebanking.com/brands/ES/Broken%20Bank/',
    ]);

    Http::fake([
        'https://cdn-logos.gocardless.com/ais/VALID_BANK.png' => Http::response('', 200, ['Content-Type' => 'image/png']),
        'https://enablebanking.com/brands/ES/Broken%20Bank/' => Http::response('', 404),
    ]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('Cleared broken logos for 1 bank(s).')
        ->expectsOutputToContain('Sent broken logo report to admin@example.com.')
        ->assertSuccessful();

    expect($validBank->fresh()->logo)->toBe('https://cdn-logos.gocardless.com/ais/VALID_BANK.png');
    expect($brokenBank->fresh()->logo)->toBeNull();

    Mail::assertSent(BrokenBankLogosReportEmail::class, function (BrokenBankLogosReportEmail $mail) use ($brokenBank) {
        return $mail->updatedBanks === [[
            'id' => $brokenBank->id,
            'name' => 'Broken Bank',
            'previous_logo' => 'https://enablebanking.com/brands/ES/Broken%20Bank/',
        ]];
    });
});

test('command does not send report when no broken logos are found', function () {
    Mail::fake();

    config(['app.admin_email' => 'admin@example.com']);

    $bank = Bank::factory()->create([
        'logo' => 'https://cdn-logos.gocardless.com/ais/VALID_BANK.png',
    ]);

    Http::fake([
        'https://cdn-logos.gocardless.com/ais/VALID_BANK.png' => Http::response('', 200, ['Content-Type' => 'image/png']),
    ]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('All bank logos are valid.')
        ->assertSuccessful();

    expect($bank->fresh()->logo)->toBe('https://cdn-logos.gocardless.com/ais/VALID_BANK.png');
    Mail::assertNothingSent();
});

test('command clears broken logos without emailing when ADMIN_EMAIL is missing', function () {
    Mail::fake();

    config(['app.admin_email' => null]);

    $brokenBank = Bank::factory()->create([
        'name' => 'Broken Bank',
        'logo' => 'https://enablebanking.com/brands/ES/Broken%20Bank/',
    ]);

    Http::fake([
        'https://enablebanking.com/brands/ES/Broken%20Bank/' => Http::response('', 404),
    ]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('Cleared broken logos for 1 bank(s).')
        ->expectsOutputToContain('ADMIN_EMAIL is not configured. Skipping report email.')
        ->assertSuccessful();

    expect($brokenBank->fresh()->logo)->toBeNull();
    Mail::assertNothingSent();
});

test('command falls back to get request when head request is not allowed', function () {
    Mail::fake();

    config(['app.admin_email' => null]);

    $bank = Bank::factory()->create([
        'logo' => 'https://whisper.money/storage/banks/logos/fallback.png',
    ]);

    Http::fake([
        'https://whisper.money/storage/banks/logos/fallback.png' => function (Request $request) {
            if ($request->method() === 'HEAD') {
                return Http::response('', 405);
            }

            return Http::response('', 200, ['Content-Type' => 'image/png']);
        },
    ]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('All bank logos are valid.')
        ->assertSuccessful();

    expect($bank->fresh()->logo)->toBe('https://whisper.money/storage/banks/logos/fallback.png');
    Mail::assertNothingSent();
});

test('command keeps locally hosted logos without making http requests', function () {
    Mail::fake();
    Http::fake();

    config(['app.admin_email' => 'admin@example.com']);

    $bank = Bank::factory()->create([
        'logo' => '/images/banks/logos/bbva.png',
    ]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('All bank logos are valid.')
        ->assertSuccessful();

    expect($bank->fresh()->logo)->toBe('/images/banks/logos/bbva.png');
    Http::assertNothingSent();
    Mail::assertNothingSent();
});

test('command clears locally hosted logos whose file is missing', function () {
    Mail::fake();
    Http::fake();

    config(['app.admin_email' => null]);

    $bank = Bank::factory()->create([
        'logo' => '/images/banks/logos/missing.png',
    ]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('Cleared broken logos for 1 bank(s).')
        ->assertSuccessful();

    expect($bank->fresh()->logo)->toBeNull();
    Http::assertNothingSent();
});

test('the broken logo report goes to every admin in ADMIN_EMAIL', function () {
    Mail::fake();

    config(['app.admin_email' => 'first@example.com, second@example.com']);

    Bank::factory()->create(['logo' => 'https://enablebanking.com/brands/ES/Broken%20Bank/']);

    Http::fake(['https://enablebanking.com/brands/ES/Broken%20Bank/' => Http::response('', 404)]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('Sent broken logo report to first@example.com, second@example.com.')
        ->assertSuccessful();

    Mail::assertSent(
        BrokenBankLogosReportEmail::class,
        fn (BrokenBankLogosReportEmail $mail): bool => $mail->hasTo('first@example.com') && $mail->hasTo('second@example.com'),
    );
});

test('command clears logos outside the logo hosts without requesting them', function () {
    Mail::fake();
    Http::fake();

    config(['app.admin_email' => 'admin@example.com']);

    $bank = Bank::factory()->create([
        'name' => 'Unlisted Bank',
        'logo' => 'https://example.com/logo.png',
    ]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('Cleared broken logos for 1 bank(s).')
        ->assertSuccessful();

    expect($bank->fresh()->logo)->toBeNull();
    Http::assertNothingSent();
    Mail::assertSent(BrokenBankLogosReportEmail::class, fn (BrokenBankLogosReportEmail $mail): bool => $mail->updatedBanks === [[
        'id' => $bank->id,
        'name' => 'Unlisted Bank',
        'previous_logo' => 'https://example.com/logo.png',
    ]]);
});

test('command only requests the logos on the logo hosts', function () {
    Mail::fake();

    config(['app.admin_email' => null]);

    Bank::factory()->create(['logo' => 'https://cdn-logos.gocardless.com/ais/VALID_BANK.png']);
    Bank::factory()->create(['logo' => 'http://cdn-logos.gocardless.com/ais/PLAIN_HTTP.png']);
    Bank::factory()->create(['logo' => 'https://storage.googleapis.com/another-bucket/logo.png']);

    Http::fake([
        'https://cdn-logos.gocardless.com/ais/VALID_BANK.png' => Http::response('', 200, ['Content-Type' => 'image/png']),
    ]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('Cleared broken logos for 2 bank(s).')
        ->assertSuccessful();

    Http::assertSentCount(1);
    Http::assertSent(fn (Request $request): bool => $request->url() === 'https://cdn-logos.gocardless.com/ais/VALID_BANK.png');
});

test('command does not follow redirects from a logo host', function () {
    Mail::fake();

    config(['app.admin_email' => null]);

    $bank = Bank::factory()->create([
        'logo' => 'https://enablebanking.com/brands/ES/Moved%20Bank/',
    ]);

    Http::fake([
        'https://enablebanking.com/brands/ES/Moved%20Bank/' => Http::response('', 302, ['Location' => 'https://example.com/logo.png']),
        'https://example.com/*' => Http::response('', 200, ['Content-Type' => 'image/png']),
    ]);

    artisan('banks:check-logos')
        ->expectsOutputToContain('Cleared broken logos for 1 bank(s).')
        ->assertSuccessful();

    expect($bank->fresh()->logo)->toBeNull();
    Http::assertNotSent(fn (Request $request): bool => str_starts_with($request->url(), 'https://example.com'));
});

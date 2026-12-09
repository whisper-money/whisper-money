<?php

use App\Mail\BankHealthAlertEmail;
use Illuminate\Contracts\Queue\ShouldQueue;

/*
 * The internal alert `banking:health` sends to the owners; the suite only sends
 * it under `Mail::fake()`, so this is where it gets rendered.
 */

/**
 * @return array<string, mixed>
 */
function brokenBank(string $name): array
{
    return [
        'display_name' => $name,
        'reason' => "Every sync of {$name} failed in the last 24 hours.",
        'notify_command' => "php artisan banking:notify-bank-users \"{$name}\"",
    ];
}

test('one broken bank is named in the subject', function () {
    $mail = new BankHealthAlertEmail([brokenBank('Banco Uno')], repeatAfterDays: 7);

    $mail->assertHasSubject('Bank connection alert: Banco Uno is broken for everyone');
});

test('several broken banks are counted in the subject', function () {
    $mail = new BankHealthAlertEmail([brokenBank('Banco Uno'), brokenBank('Banco Dos')], repeatAfterDays: 7);

    $mail->assertHasSubject('Bank connection alert: 2 banks are broken for everyone');
});

test('the body lists each bank with its reason and a dry-run command ready to paste', function () {
    $mail = new BankHealthAlertEmail([brokenBank('Banco Uno'), brokenBank('Banco Dos')], repeatAfterDays: 7);

    $mail->assertSeeInHtml('2 bank(s) broken for everyone')
        ->assertSeeInOrderInHtml(['Banco Uno', 'Every sync of Banco Uno failed in the last 24 hours.', 'Banco Dos'])
        ->assertSeeInHtml('php artisan banking:notify-bank-users "Banco Uno" --dry-run', false)
        ->assertDontSeeInHtml('&quot;', false)
        ->assertSeeInText('php artisan banking:notify-bank-users "Banco Dos" --dry-run')
        ->assertSeeInHtml('These bank(s) will not be reported again for 7 day(s), whether or not you send anything.')
        ->assertSeeInHtml('php artisan banking:health')
        ->assertDontSeeInHtml('Check Enable Banking first.');
});

test('a provider-wide outage tells the reader to check Enable Banking first', function () {
    $mail = new BankHealthAlertEmail([brokenBank('Banco Uno')], repeatAfterDays: 3, looksLikeProviderOutage: true);

    $mail->assertSeeInHtml('Check Enable Banking first.')
        ->assertSeeInHtml('3 day(s)');
});

test('it is sent right away, not queued, and carries no attachments', function () {
    $mail = new BankHealthAlertEmail([brokenBank('Banco Uno')], repeatAfterDays: 7);

    expect($mail)->not->toBeInstanceOf(ShouldQueue::class)
        ->and($mail->attachments())->toBe([]);
});

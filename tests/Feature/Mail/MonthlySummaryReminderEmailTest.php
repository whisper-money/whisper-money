<?php

use App\Mail\Drip\MonthlySummaryReminderEmail;
use App\Models\User;
use Carbon\Carbon;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Queue\Middleware\RateLimited;
use Illuminate\Support\Facades\App;
use Illuminate\Support\Facades\URL;

/*
 * The monthly summary nudge, rendered as the reader gets it.
 *
 * Current behaviour, and a bug: the mailable's public `$deadline` (a Carbon)
 * is merged into the view data after `contentData()`, so it overrides the
 * formatted `deadline` and the body prints "2026-12-10 00:00:00" instead of
 * "10 December". Reported in the PR that added this test, to be fixed on
 * `main`; the deadline assertions change with that fix.
 */

function monthlySummaryReminder(User $user): MonthlySummaryReminderEmail
{
    return new MonthlySummaryReminderEmail($user, Carbon::parse('2026-11-01'), Carbon::parse('2026-12-10'));
}

test('it names the month and the deadline the summary goes out on anyway', function () {
    $user = User::factory()->create(['name' => 'Ana']);

    $mail = monthlySummaryReminder($user);

    $mail->assertHasSubject('Your November summary is waiting on your data')
        ->assertFrom(config('mail.drip_from.address', 'hi@whisper.money'))
        ->assertSeeInHtml('Your November summary is waiting on you')
        ->assertSeeInHtml('Hi Ana,')
        ->assertSeeInHtml('It goes out on 2026-12-10 00:00:00 whatever happens.')
        ->assertSeeInHtml('Update my data')
        ->assertSeeInHtml(route('dashboard'))
        ->assertSeeInHtml('And if you are done with November and there is nothing left to add, ignore this: the summary will arrive on its own.')
        ->assertSeeInHtml('Turn the monthly summary off');
});

test('it carries a signed one-click unsubscribe link, in the body and in the headers', function () {
    $user = User::factory()->create();

    $mail = monthlySummaryReminder($user);
    $unsubscribeUrl = URL::signedRoute('monthly-summaries.unsubscribe', ['user' => $user->id]);

    $mail->assertSeeInHtml(e($unsubscribeUrl), false);

    expect($mail->headers()->text)->toBe([
        'List-Unsubscribe' => "<{$unsubscribeUrl}>",
        'List-Unsubscribe-Post' => 'List-Unsubscribe=One-Click',
    ]);
});

test('it is translated into the app locale, the month name included', function () {
    $user = User::factory()->create();

    App::setLocale('es');
    $mail = monthlySummaryReminder($user);

    $mail->assertHasSubject('Tu resumen de noviembre espera tus datos')
        ->assertSeeInHtml('Desactivar el resumen mensual')
        ->assertSeeInHtml('Sale el 2026-12-10 00:00:00 pase lo que pase.');
});

test('it goes out on the emails queue, rate limited and retried', function () {
    $mail = monthlySummaryReminder(User::factory()->create());

    expect($mail)->toBeInstanceOf(ShouldQueue::class)
        ->and($mail->queue)->toBe('emails')
        ->and($mail->tries)->toBe(5)
        ->and($mail->middleware()[0])->toBeInstanceOf(RateLimited::class);
});

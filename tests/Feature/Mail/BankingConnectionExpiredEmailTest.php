<?php

use App\Mail\BankingConnectionExpiredEmail;
use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Queue\Middleware\RateLimited;

/*
 * The email a sync sends when a bank connection expires; the suite only sends
 * it under `Mail::fake()`, so this is where it gets rendered.
 */

test('it asks the user to reconnect the bank by name, with a button to do it', function () {
    $user = User::factory()->create(['name' => 'Ana']);
    $connection = BankingConnection::factory()->create(['user_id' => $user->id, 'aspsp_name' => 'Banco Uno']);

    $mail = new BankingConnectionExpiredEmail($user, $connection);

    $mail->assertHasSubject('Action required: reconnect Banco Uno')
        ->assertSeeInHtml('Reconnect your Banco Uno account')
        ->assertSeeInHtml('Hi Ana,')
        ->assertSeeInHtml('Your Banco Uno connection has expired, so we cannot sync new transactions until you reconnect it.')
        ->assertSeeInHtml('Reconnect Account')
        ->assertSeeInHtml(route('open-banking.reconnect', $connection))
        ->assertSeeInHtml('If the button does not work, open your connection settings and reconnect Banco Uno from there.')
        ->assertSeeInHtml('Founders of Whisper Money');
});

test('it is translated into the locale it is rendered in', function () {
    $user = User::factory()->create(['name' => 'Ana']);
    $connection = BankingConnection::factory()->create(['user_id' => $user->id, 'aspsp_name' => 'Banco Uno']);

    $mail = (new BankingConnectionExpiredEmail($user, $connection))->locale('es');

    $mail->assertHasSubject('Acción necesaria: vuelve a conectar Banco Uno')
        ->assertSeeInHtml('Volver a conectar');
});

test('it goes out on the emails queue, rate limited and retried', function () {
    $user = User::factory()->create();
    $mail = new BankingConnectionExpiredEmail($user, BankingConnection::factory()->create(['user_id' => $user->id]));

    expect($mail)->toBeInstanceOf(ShouldQueue::class)
        ->and($mail->queue)->toBe('emails')
        ->and($mail->tries)->toBe(5)
        ->and($mail->backoff)->toBe([2, 5, 10, 30])
        ->and($mail->middleware()[0])->toBeInstanceOf(RateLimited::class);
});

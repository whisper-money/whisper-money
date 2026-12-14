<?php

use App\Contracts\BankingProviderInterface;
use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Exceptions\Banking\EnableBankingAppAuthenticationException;
use App\Exceptions\Banking\TransientBankingProviderException;
use App\Mail\BankingConnectionActionRequiredEmail;
use App\Models\BankingConnection;
use GuzzleHttp\Psr7\Response;
use Illuminate\Contracts\Debug\ExceptionHandler;
use Illuminate\Http\Client\RequestException;
use Illuminate\Log\Events\MessageLogged;
use Illuminate\Support\Facades\Event;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;

/**
 * A scheduled Enable Banking sync on its final attempt, end to end: the real
 * provider against faked HTTP, the real syncer, the real job.
 *
 * @return array{0: BankingConnection, 1: list<array{string, string}>, 2: ?Throwable}
 */
function syncEnableBankingAgainst(array $responses): array
{
    Mail::fake();

    $connection = enableBankingConnectionWithAccounts(1);
    app()->instance(BankingProviderInterface::class, enableBankingProviderForTest());

    Http::fake($responses);

    $logged = [];
    Event::listen(MessageLogged::class, function (MessageLogged $event) use (&$logged): void {
        $logged[] = [$event->level, $event->message];
    });

    $thrown = null;

    try {
        runSync(finalAttemptJobFor($connection));
    } catch (Throwable $e) {
        $thrown = $e;
    }

    return [$connection->refresh(), $logged, $thrown];
}

dataset('unnamed enable banking refusals', [
    'a 401 UNAUTHORIZED' => [fn () => Http::response(['error' => 'UNAUTHORIZED'], 401)],
    'a 401 with no body' => [fn () => Http::response('', 401)],
    'a 403 with no detail' => [fn () => Http::response(['code' => 403, 'message' => 'Forbidden', 'detail' => null], 403)],
]);

test('our credentials refused on every call leave the connection retrying quietly and tell us, not the user', function (Closure $refusal) {
    [$connection, $logged, $thrown] = syncEnableBankingAgainst([
        'api.enablebanking.com/*' => $refusal(),
    ]);

    expect($thrown)->toBeInstanceOf(EnableBankingAppAuthenticationException::class)
        ->and($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->action_required_reason)->toBeNull()
        ->and($connection->consecutive_sync_failures)->toBe(0)
        ->and($connection->requiresUserAction())->toBeFalse()
        ->and($connection->error_message)->toBe(__('The bank provider is temporarily unavailable. We will try syncing again later.'))
        ->and($logged)->toContain(['error', 'Banking sync failed'])
        ->and($logged)->toContain(['error', 'EnableBanking API error']);

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
})->with('unnamed enable banking refusals');

test('our credentials refused on the transactions call alone are not charged to the user', function (Closure $refusal) {
    [$connection, $logged, $thrown] = syncEnableBankingAgainst([
        'api.enablebanking.com/accounts/ext-1/balances*' => Http::response(['balances' => []]),
        'api.enablebanking.com/accounts/ext-1/transactions*' => $refusal(),
    ]);

    expect($thrown)->toBeInstanceOf(EnableBankingAppAuthenticationException::class)
        ->and($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->action_required_reason)->toBeNull()
        ->and($connection->consecutive_sync_failures)->toBe(0)
        ->and($logged)->toContain(['error', 'Banking sync failed']);

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
})->with('unnamed enable banking refusals');

test('our credentials refused on the balances call alone do not expire the connection when the session cannot be read', function (Closure $refusal) {
    // Balance failures never end a run. The session lookup that decides
    // whether the consent is gone is refused too, so nothing expires.
    [$connection, $logged, $thrown] = syncEnableBankingAgainst([
        'api.enablebanking.com/accounts/ext-1/balances*' => $refusal(),
        'api.enablebanking.com/sessions/*' => $refusal(),
        'api.enablebanking.com/accounts/ext-1/transactions*' => Http::response(['transactions' => []]),
    ]);

    expect($thrown)->toBeNull()
        ->and($connection->status)->toBe(BankingConnectionStatus::Active)
        ->and($connection->action_required_reason)->toBeNull()
        ->and($logged)->toContain(['error', 'EnableBanking API error']);

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
})->with('unnamed enable banking refusals');

test('an expired session still asks the user to reconnect', function () {
    [$connection, , $thrown] = syncEnableBankingAgainst([
        'api.enablebanking.com/accounts/ext-1/balances*' => Http::response(['balances' => []]),
        'api.enablebanking.com/accounts/ext-1/transactions*' => Http::response(['code' => 401, 'error' => 'EXPIRED_SESSION'], 401),
        'api.enablebanking.com/sessions/*' => Http::response(['code' => 401, 'error' => 'EXPIRED_SESSION'], 401),
    ]);

    expect($thrown)->toBeNull()
        ->and($connection->status)->toBe(BankingConnectionStatus::Expired)
        ->and($connection->action_required_reason)->toBe(BankingConnectionActionReason::ConsentExpired);

    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, 1);
});

test('a bank asking for the user is still a transient fault', function () {
    [$connection, , $thrown] = syncEnableBankingAgainst([
        'api.enablebanking.com/accounts/ext-1/balances*' => Http::response(['balances' => []]),
        'api.enablebanking.com/accounts/ext-1/transactions*' => Http::response([
            'code' => 403,
            'message' => 'PSU action required',
            'detail' => ['error_name' => 'PsuActionRequiredException'],
        ], 403),
    ]);

    expect($thrown)->toBeInstanceOf(TransientBankingProviderException::class)
        ->and($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->action_required_reason)->toBeNull()
        ->and($connection->consecutive_sync_failures)->toBe(0);

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
});

test('our credentials being refused is reported, once an hour however many connections hit it', function () {
    $reported = 0;
    $handler = app(ExceptionHandler::class);
    $handler->reportable(function (EnableBankingAppAuthenticationException $e) use (&$reported): bool {
        $reported++;

        return false;
    });

    $refusal = fn () => new EnableBankingAppAuthenticationException(
        401,
        '/accounts/{id}/transactions',
        new RequestException(new Illuminate\Http\Client\Response(new Response(401))),
    );

    $handler->report($refusal());
    $handler->report($refusal());

    expect($reported)->toBe(1);

    $this->travel(61)->minutes();
    $handler->report($refusal());

    expect($reported)->toBe(2);
});

<?php

use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Exceptions\Banking\TransientBankingProviderException;
use App\Jobs\SyncBankingConnectionJob;
use App\Mail\BankingConnectionActionRequiredEmail;
use App\Models\Account;
use App\Models\BankingConnection;
use App\Models\User;
use App\Services\Banking\BalanceSyncService;
use App\Services\Banking\TransactionSyncService;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;

use function Pest\Laravel\actingAs;

beforeEach(function () {
    Mail::fake();
});

/**
 * An Enable Banking connection whose syncs have been failing since
 * `$brokenAt`, with one scheduled retry spent.
 *
 * @param  array<string, mixed>  $attributes
 */
function connectionBrokenSince(?Carbon $brokenAt, array $attributes = []): BankingConnection
{
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->error()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDays(3),
        'consecutive_sync_failures' => 1,
        'valid_until' => now()->addMonth(),
        ...$attributes,
    ]);
    // `broken_at` is stamped by the model on a status change, so it is set apart.
    $connection->forceFill(['broken_at' => $brokenAt])->saveQuietly();
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-1',
    ]);

    return $connection->refresh();
}

function bankRejection(string $providerCode = 'ASPSP_ERROR'): TransientBankingProviderException
{
    return new TransientBankingProviderException(
        'EnableBanking bank connector failed while fetching account transactions.',
        provider: 'enablebanking',
        statusCode: 400,
        providerCode: $providerCode,
        operation: 'transactions',
    );
}

function failFinalAttemptWith(BankingConnection $connection, Throwable $error): BankingConnection
{
    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andThrow($error);

    try {
        runSync(finalAttemptJobFor($connection), $transactionSync, Mockery::mock(BalanceSyncService::class));
    } catch (Throwable) {
        // A final attempt rethrows so the queue records the failure.
    }

    return $connection->refresh();
}

test('a bank that keeps rejecting the connection for over a day hands it to the user and keeps retrying', function () {
    $connection = failFinalAttemptWith(connectionBrokenSince(now()->subDay()->subMinute()), bankRejection());

    expect($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->action_required_reason)->toBe(BankingConnectionActionReason::BankKeepsRejecting)
        ->and($connection->consecutive_sync_failures)->toBe(1)
        ->and($connection->requiresUserAction())->toBeTrue()
        ->and(BankingConnection::query()->requiringUserAction()->whereKey($connection->id)->exists())->toBeTrue()
        ->and(BankingConnection::query()->awaitingReconnectReminder()->whereKey($connection->id)->exists())->toBeTrue()
        ->and(BankingConnection::query()->eligibleForScheduledSync()->whereKey($connection->id)->exists())->toBeTrue();

    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, fn (BankingConnectionActionRequiredEmail $mail): bool => $mail->hasTo($connection->user->email)
        && $mail->reason === BankingConnectionActionReason::BankKeepsRejecting);
});

test('the next rejection of a flagged connection does not email again', function () {
    $connection = failFinalAttemptWith(connectionBrokenSince(now()->subDays(2)), bankRejection());
    $connection = failFinalAttemptWith($connection, bankRejection());

    expect($connection->action_required_reason)->toBe(BankingConnectionActionReason::BankKeepsRejecting)
        ->and($connection->consecutive_sync_failures)->toBe(1);
    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, 1);
});

test('a bank rejection the user does not hear about yet', function (?Carbon $brokenAt, string $providerCode, array $attributes) {
    $connection = failFinalAttemptWith(connectionBrokenSince($brokenAt, $attributes), bankRejection($providerCode));

    expect($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->action_required_reason)->toBeNull()
        ->and($connection->requiresUserAction())->toBeFalse();
    Mail::assertNothingQueued();
})->with([
    'rejecting for under a day' => fn () => [now()->subHours(23), 'ASPSP_ERROR', []],
    'first failure' => fn () => [null, 'ASPSP_ERROR', []],
    'another transient error' => fn () => [now()->subDays(2), 'SERVICE_UNAVAILABLE', []],
    'another provider' => fn () => [now()->subDays(2), 'ASPSP_ERROR', ['provider' => 'kraken']],
]);

test('a sync that goes through after the flag brings the connection back', function () {
    $connection = BankingConnection::factory()->requiringUserAction(BankingConnectionActionReason::BankKeepsRejecting)->create([
        'last_synced_at' => now()->subDays(3),
        'valid_until' => now()->addMonth(),
    ]);
    Account::factory()->connected()->create([
        'user_id' => $connection->user_id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-1',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andReturn(0);
    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->andReturnNull();

    runSync(new SyncBankingConnectionJob($connection), $transactionSync, $balanceSync);

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active)
        ->and($connection->action_required_reason)->toBeNull()
        ->and($connection->broken_at)->toBeNull()
        ->and($connection->requiresUserAction())->toBeFalse();
});

test('reconnecting clears the flag', function () {
    $connection = BankingConnection::factory()->requiringUserAction(BankingConnectionActionReason::BankKeepsRejecting)->create();

    $connection->activateWithSession(['session_id' => 'new-session', 'access' => ['valid_until' => now()->addDays(90)]]);

    expect($connection->refresh()->action_required_reason)->toBeNull()
        ->and($connection->requiresUserAction())->toBeFalse();
});

test('a connection already parked for another reason keeps it', function () {
    $connection = connectionBrokenSince(now()->subDays(2), [
        'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES + 1,
        'action_required_reason' => BankingConnectionActionReason::AuthFailed,
    ]);

    $connection = failFinalAttemptWith($connection, bankRejection());

    expect($connection->action_required_reason)->toBe(BankingConnectionActionReason::AuthFailed)
        ->and($connection->consecutive_sync_failures)->toBe(SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES + 1);
    Mail::assertNothingQueued();
});

test('a manual retry the bank rejects again leaves the connection with its owner, without a second email', function () {
    Queue::fake();
    $connection = failFinalAttemptWith(connectionBrokenSince(now()->subDays(2)), bankRejection());

    actingAs($connection->user)->post(route('settings.connections.sync', $connection));
    $connection = failFinalAttemptWith($connection->refresh(), bankRejection());

    expect($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->action_required_reason)->toBe(BankingConnectionActionReason::BankKeepsRejecting)
        ->and($connection->requiresUserAction())->toBeTrue();
    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, 1);
});

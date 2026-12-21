<?php

use App\Actions\OpenBanking\RequireUserAction;
use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingConnectionUserAction;
use App\Enums\SuppressionReason;
use App\Exceptions\Banking\TransientBankingProviderException;
use App\Jobs\SyncBankingConnectionJob;
use App\Mail\BankingConnectionActionRequiredEmail;
use App\Models\Account;
use App\Models\BankingConnection;
use App\Models\SuppressedEmailAddress;
use App\Models\User;
use App\Services\Banking\BalanceSyncService;
use App\Services\Banking\TransactionSyncService;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;
use Inertia\Testing\AssertableInertia as Assert;

use function Pest\Laravel\actingAs;

beforeEach(function () {
    Mail::fake();
});

/**
 * An Enable Banking connection one scheduled retry away from running out of
 * its budget, whose next sync fails with the given error on the final attempt.
 */
function failFinalAttemptAtTheEdgeOfTheBudget(Throwable $error): BankingConnection
{
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->error()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDays(2),
        'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES - 1,
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-1',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andThrow($error);

    try {
        runSync(finalAttemptJobFor($connection), $transactionSync, Mockery::mock(BalanceSyncService::class));
    } catch (Throwable) {
        // A final attempt rethrows so the queue records the failure.
    }

    return $connection->refresh();
}

test('a sync that spends the last scheduled retry hands the connection to the user', function () {
    $connection = failFinalAttemptAtTheEdgeOfTheBudget(new RuntimeException('Bank said no.'));

    expect($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->consecutive_sync_failures)->toBe(SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES)
        ->and($connection->action_required_reason)->toBe(BankingConnectionActionReason::SyncKeepsFailing)
        ->and($connection->requiresUserAction())->toBeTrue()
        ->and(BankingConnection::query()->awaitingReconnectReminder()->whereKey($connection->id)->exists())->toBeTrue();

    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, fn (BankingConnectionActionRequiredEmail $mail) => $mail->hasTo($connection->user->email)
        && $mail->reason === BankingConnectionActionReason::SyncKeepsFailing);
});

test('a provider outage on the last scheduled retry tells the user nothing', function () {
    $connection = failFinalAttemptAtTheEdgeOfTheBudget(new TransientBankingProviderException(
        'Bank connector down.',
        provider: 'enablebanking',
        statusCode: 503,
    ));

    expect($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->consecutive_sync_failures)->toBe(SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES - 1)
        ->and($connection->action_required_reason)->toBeNull()
        ->and($connection->requiresUserAction())->toBeFalse()
        ->and(BankingConnection::query()->requiringUserAction()->whereKey($connection->id)->exists())->toBeFalse();

    Mail::assertNothingQueued();
});

test('a connection already waiting on the user is not emailed again', function () {
    $connection = BankingConnection::factory()->create();
    $action = app(RequireUserAction::class);

    $action->handle($connection, BankingConnectionActionReason::AuthFailed);
    $action->handle($connection->refresh(), BankingConnectionActionReason::SyncKeepsFailing);

    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, 1);
    expect($connection->refresh()->action_required_reason)->toBe(BankingConnectionActionReason::SyncKeepsFailing);
});

test('a connection that synced again is emailed when it breaks again', function () {
    $connection = BankingConnection::factory()->create();
    $action = app(RequireUserAction::class);

    $action->handle($connection, BankingConnectionActionReason::ConsentExpired);
    $connection->activateWithSession(['session_id' => 'new-session', 'access' => ['valid_until' => now()->addDays(90)]]);

    expect($connection->refresh()->action_required_reason)->toBeNull()
        ->and($connection->requiresUserAction())->toBeFalse();

    $action->handle($connection, BankingConnectionActionReason::ConsentExpired);

    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, 2);
});

test('a manual retry that fails again does not email a second time', function () {
    Queue::fake();
    $connection = BankingConnection::factory()->kraken()->create();
    app(RequireUserAction::class)->handle($connection, BankingConnectionActionReason::AuthFailed);

    actingAs($connection->user)->post(route('settings.connections.sync', $connection))->assertSessionHas('success');
    expect($connection->refresh()->status)->toBe(BankingConnectionStatus::Active);
    app(RequireUserAction::class)->handle($connection->refresh(), BankingConnectionActionReason::AuthFailed);

    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, 1);
    expect($connection->refresh()->requiresUserAction())->toBeTrue();
});

test('a connection handed to the user leaves the scheduled rotation', function (BankingConnectionActionReason $reason) {
    $connection = BankingConnection::factory()->create(['consecutive_sync_failures' => 0, 'valid_until' => now()->addMonth()]);

    app(RequireUserAction::class)->handle($connection, $reason);

    expect(BankingConnection::query()->eligibleForScheduledSync()->whereKey($connection->id)->exists())->toBeFalse()
        ->and(BankingConnection::query()->requiringUserAction()->whereKey($connection->id)->exists())->toBeTrue();
})->with(array_filter(BankingConnectionActionReason::cases(), fn (BankingConnectionActionReason $reason): bool => $reason->leavesScheduledRotation()));

test('a bank that keeps rejecting the connection hands it to the user without spending its retries', function () {
    $connection = BankingConnection::factory()->create(['status' => BankingConnectionStatus::Error, 'consecutive_sync_failures' => 1, 'valid_until' => now()->addMonth()]);

    app(RequireUserAction::class)->handle($connection, BankingConnectionActionReason::BankKeepsRejecting);

    $connection->refresh();
    expect($connection->consecutive_sync_failures)->toBe(1)
        ->and($connection->requiresUserAction())->toBeTrue()
        ->and(BankingConnection::query()->eligibleForScheduledSync()->whereKey($connection->id)->exists())->toBeTrue()
        ->and(BankingConnection::query()->requiringUserAction()->whereKey($connection->id)->exists())->toBeTrue()
        ->and(BankingConnection::query()->awaitingReconnectReminder()->whereKey($connection->id)->exists())->toBeTrue();
    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, fn (BankingConnectionActionRequiredEmail $mail): bool => $mail->reason === BankingConnectionActionReason::BankKeepsRejecting);
});

test('a connection that broke before reasons were recorded reads its reason off its state', function (array $attributes, BankingConnectionActionReason $reason) {
    $connection = BankingConnection::factory()->create([...$attributes, 'action_required_reason' => null]);

    expect($connection->actionRequiredReason())->toBe($reason);
})->with([
    'expired' => [['status' => BankingConnectionStatus::Expired, 'valid_until' => now()->subDay()], BankingConnectionActionReason::ConsentExpired],
    'consent ran out unflagged' => [['status' => BankingConnectionStatus::Active, 'valid_until' => now()->subDay()], BankingConnectionActionReason::ConsentExpired],
    'parked by an auth failure' => [['status' => BankingConnectionStatus::Error, 'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES + 1, 'valid_until' => now()->addMonth()], BankingConnectionActionReason::AuthFailed],
    'out of retries' => [['status' => BankingConnectionStatus::Error, 'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES, 'valid_until' => now()->addMonth()], BankingConnectionActionReason::SyncKeepsFailing],
]);

test('the state is set even when the owner cannot receive email', function () {
    $connection = BankingConnection::factory()->create();
    SuppressedEmailAddress::suppress($connection->user->email, SuppressionReason::Bounce);

    app(RequireUserAction::class)->handle($connection, BankingConnectionActionReason::AuthFailed);

    expect($connection->refresh()->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->requiresUserAction())->toBeTrue();
    Mail::assertNothingQueued();
});

test('every reason leaves the connection in the status its notices read', function (BankingConnectionActionReason $reason, BankingConnectionStatus $status) {
    $connection = BankingConnection::factory()->create();

    app(RequireUserAction::class)->handle($connection, $reason, ['error_message' => 'kept']);

    $connection->refresh();
    expect($connection->status)->toBe($status)
        ->and($connection->error_message)->toBe('kept')
        ->and($connection->actionRequiredReason())->toBe($reason)
        ->and($connection->broken_at)->not->toBeNull();
})->with([
    'consent expired' => [BankingConnectionActionReason::ConsentExpired, BankingConnectionStatus::Expired],
    'auth failed' => [BankingConnectionActionReason::AuthFailed, BankingConnectionStatus::Error],
    'sync keeps failing' => [BankingConnectionActionReason::SyncKeepsFailing, BankingConnectionStatus::Error],
    'bank keeps rejecting' => [BankingConnectionActionReason::BankKeepsRejecting, BankingConnectionStatus::Error],
]);

test('the predicate and the query agree on which connections need the user', function (array $attributes, bool $expected) {
    $connection = BankingConnection::factory()->create($attributes);

    expect($connection->requiresUserAction())->toBe($expected)
        ->and(BankingConnection::query()->requiringUserAction()->whereKey($connection->id)->exists())->toBe($expected);
})->with([
    'active' => [['status' => BankingConnectionStatus::Active, 'valid_until' => now()->addMonth()], false],
    'active, consent ran out unflagged' => [['status' => BankingConnectionStatus::Active, 'valid_until' => now()->subMinute()], true],
    'active api key, no consent' => [['provider' => 'kraken', 'status' => BankingConnectionStatus::Active, 'valid_until' => null], false],
    'expired' => [['status' => BankingConnectionStatus::Expired, 'valid_until' => now()->subDay()], true],
    'error, retries left' => [['status' => BankingConnectionStatus::Error, 'consecutive_sync_failures' => 1, 'valid_until' => now()->addMonth()], false],
    'error, out of retries' => [['status' => BankingConnectionStatus::Error, 'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES, 'valid_until' => now()->addMonth()], true],
    'error, reason left from a break the user retried by hand' => [['status' => BankingConnectionStatus::Error, 'consecutive_sync_failures' => 1, 'action_required_reason' => BankingConnectionActionReason::AuthFailed, 'valid_until' => now()->addMonth()], false],
    'error, bank keeps rejecting, retries left' => [['status' => BankingConnectionStatus::Error, 'consecutive_sync_failures' => 0, 'action_required_reason' => BankingConnectionActionReason::BankKeepsRejecting, 'valid_until' => now()->addMonth()], true],
    'error, bank keeps rejecting, out of retries' => [['status' => BankingConnectionStatus::Error, 'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES, 'action_required_reason' => BankingConnectionActionReason::BankKeepsRejecting, 'valid_until' => now()->addMonth()], true],
    'active, bank rejecting reason left over' => [['status' => BankingConnectionStatus::Active, 'action_required_reason' => BankingConnectionActionReason::BankKeepsRejecting, 'valid_until' => now()->addMonth()], false],
    'error, consent ran out' => [['status' => BankingConnectionStatus::Error, 'valid_until' => now()->subDay()], true],
    'pending, a reconnect of a broken connection left at the bank' => [fn (): array => ['status' => BankingConnectionStatus::Pending, 'broken_at' => now()->subDays(7), 'updated_at' => now()->subMinutes(BankingConnection::ABANDONED_RECONNECT_GRACE_MINUTES), 'action_required_reason' => BankingConnectionActionReason::ConsentExpired, 'valid_until' => now()->subDays(7)], true],
    'pending, a reconnect of a broken connection still at the bank' => [fn (): array => ['status' => BankingConnectionStatus::Pending, 'broken_at' => now()->subDays(7), 'updated_at' => now()->subMinutes(BankingConnection::ABANDONED_RECONNECT_GRACE_MINUTES - 1), 'action_required_reason' => BankingConnectionActionReason::ConsentExpired, 'valid_until' => now()->subDays(7)], false],
    'pending, reason left over' => [['status' => BankingConnectionStatus::Pending, 'action_required_reason' => BankingConnectionActionReason::ConsentExpired, 'valid_until' => now()->subDay()], false],
    'revoked' => [['status' => BankingConnectionStatus::Revoked, 'valid_until' => now()->subDay()], false],
]);

test('the action asked of the user depends only on the provider', function () {
    expect(BankingConnection::factory()->make()->userAction())->toBe(BankingConnectionUserAction::Reconnect);

    foreach (['indexaCapital', 'binance', 'bitpanda', 'kraken', 'coinbase', 'interactiveBrokers', 'wise'] as $state) {
        expect(BankingConnection::factory()->{$state}()->make()->userAction())->toBe(BankingConnectionUserAction::UpdateCredentials);
    }
});

test('the connections page carries the action-required flag for every connection', function () {
    $user = User::factory()->onboarded()->create();
    $healthy = BankingConnection::factory()->for($user)->create(['valid_until' => now()->addMonth()]);
    $retrying = BankingConnection::factory()->error()->for($user)->create(['valid_until' => now()->addMonth()]);
    $expired = BankingConnection::factory()->expired()->for($user)->create();
    $apiKey = BankingConnection::factory()->kraken()->requiringUserAction(BankingConnectionActionReason::AuthFailed)->for($user)->create();

    actingAs($user)->withoutVite()->get(route('settings.connections.index'))
        ->assertInertia(function (Assert $page) use ($healthy, $retrying, $expired, $apiKey) {
            $connections = collect($page->toArray()['props']['connections'])->keyBy('id');

            expect($connections[$healthy->id])->toMatchArray(['requires_action' => false, 'action_reason' => null, 'required_action' => null])
                ->and($connections[$retrying->id])->toMatchArray(['requires_action' => false, 'action_reason' => null, 'required_action' => null])
                ->and($connections[$expired->id])->toMatchArray(['requires_action' => true, 'action_reason' => 'consent_expired', 'required_action' => 'reconnect'])
                ->and($connections[$apiKey->id])->toMatchArray(['requires_action' => true, 'action_reason' => 'auth_failed', 'required_action' => 'update_credentials'])
                ->and($connections[$apiKey->id])->not->toHaveKey('action_required_reason');
        });
});

test('the email asks to reconnect a bank and to update the credentials of an api-key provider', function () {
    $user = User::factory()->create();
    $bank = BankingConnection::factory()->for($user)->create(['aspsp_name' => 'Santander']);
    $broker = BankingConnection::factory()->indexaCapital()->for($user)->create();

    $reconnect = new BankingConnectionActionRequiredEmail($user, $bank, BankingConnectionActionReason::ConsentExpired);
    $reconnect->assertHasSubject('Action required: reconnect Santander');
    $reconnect->assertSeeInHtml(route('open-banking.reconnect', $bank));
    $reconnect->assertSeeInText('Your Santander connection has expired');

    $credentials = new BankingConnectionActionRequiredEmail($user, $broker, BankingConnectionActionReason::AuthFailed);
    $credentials->assertHasSubject("Action required: {$broker->aspsp_name} connection needs attention");
    $credentials->assertSeeInHtml(route('settings.connections.index'));
    $credentials->assertSeeInText('generate a new API token');
    $credentials->assertDontSeeInHtml(route('open-banking.reconnect', $broker));
});

test('the migration gives connections already waiting on the user the reason the job would have recorded', function () {
    $expired = BankingConnection::factory()->expired()->create();
    $authFailed = BankingConnection::factory()->error()->create(['consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES + 1]);
    $outOfRetries = BankingConnection::factory()->error()->create(['consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES]);
    $retrying = BankingConnection::factory()->error()->create(['consecutive_sync_failures' => 1]);
    $healthy = BankingConnection::factory()->create();
    BankingConnection::query()->update(['action_required_reason' => null]);

    $migration = require database_path('migrations/2026_12_14_115012_add_action_required_reason_to_banking_connections_table.php');
    (fn () => $this->backfillActionRequiredReason())->call($migration);

    expect($expired->fresh()->action_required_reason)->toBe(BankingConnectionActionReason::ConsentExpired)
        ->and($authFailed->fresh()->action_required_reason)->toBe(BankingConnectionActionReason::AuthFailed)
        ->and($outOfRetries->fresh()->action_required_reason)->toBe(BankingConnectionActionReason::SyncKeepsFailing)
        ->and($retrying->fresh()->action_required_reason)->toBeNull()
        ->and($healthy->fresh()->action_required_reason)->toBeNull();
});

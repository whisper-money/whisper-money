<?php

use App\Contracts\BankingProviderInterface;
use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingConnectionUserAction;
use App\Enums\BankingSyncLogStatus;
use App\Enums\BankingSyncTrigger;
use App\Enums\DripEmailType;
use App\Enums\TransactionSource;
use App\Exceptions\Banking\EnableBankingAppAuthenticationException;
use App\Exceptions\Banking\ExpiredBankingSessionException;
use App\Exceptions\Banking\TransientBankingProviderException;
use App\Jobs\SendDailyBankTransactionsSyncedEmailJob;
use App\Jobs\SyncBankingConnectionJob;
use App\Jobs\SyncBinanceHistoricalBalancesJob;
use App\Mail\BankingConnectionActionRequiredEmail;
use App\Mail\BankTransactionsSyncedEmail;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\BankingSyncLog;
use App\Models\Transaction;
use App\Models\User;
use App\Models\UserMailLog;
use App\Services\Banking\BalanceSyncService;
use App\Services\Banking\TransactionSyncService;
use App\Services\Forecast\RecurringCharges;
use Carbon\Carbon;
use GuzzleHttp\Psr7\Response;
use Illuminate\Contracts\Debug\ExceptionHandler;
use Illuminate\Contracts\Queue\Job;
use Illuminate\Http\Client\RequestException;
use Illuminate\Queue\MaxAttemptsExceededException;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;
use Sentry\SentrySdk;
use Sentry\State\Hub;
use Sentry\State\Scope;

it('sets sentry user and banking connection context for sync jobs', function () {
    SentrySdk::setCurrentHub(new Hub);

    $user = User::factory()->create([
        'name' => 'Private Name',
        'email' => 'sync-user@example.com',
    ]);
    $connection = BankingConnection::factory()->awaitingMapping()->create([
        'user_id' => $user->id,
        'provider' => 'binance',
    ]);

    $job = new SyncBankingConnectionJob($connection);
    runSync($job);

    SentrySdk::getCurrentHub()->configureScope(function (Scope $scope) use ($user, $connection): void {
        $sentryUser = $scope->getUser();
        $tags = (fn (): array => $this->tags)->call($scope);
        $contexts = (fn (): array => $this->contexts)->call($scope);

        expect($sentryUser)->not->toBeNull()
            ->and($sentryUser->getId())->toBe((string) $user->id)
            ->and($sentryUser->getEmail())->toBe('sync-user@example.com')
            ->and($sentryUser->getUsername())->toBeNull()
            ->and($tags['banking_connection_id'])->toBe((string) $connection->id)
            ->and($contexts['banking_connection'])->toMatchArray([
                'id' => $connection->id,
                'provider' => 'binance',
                'status' => BankingConnectionStatus::AwaitingMapping->value,
            ]);
    });
});

test('first sync calculates historical balances', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldReceive('calculateHistoricalBalances')->once();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);
});

test('subsequent syncs do not calculate historical balances', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);
    // The backfill already landed once, which is what makes it a routine sync
    // rather than one still owed a balance to walk back from.
    AccountBalance::factory()->create([
        'account_id' => $account->id,
        'balance_date' => now()->subDay()->toDateString(),
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldNotReceive('calculateHistoricalBalances');

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);
});

test('a sync that brings history in bulk forgets the recurring charges kept for the connection\'s space, a routine one does not', function (?string $lastSyncedAt, bool $fullSync, BankingSyncTrigger $trigger, bool $forgets) {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => $lastSyncedAt === null ? null : Carbon::parse($lastSyncedAt),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);
    AccountBalance::factory()->create(['account_id' => $account->id, 'balance_date' => now()->subDay()->toDateString()]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturn(0);
    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldReceive('calculateHistoricalBalances');

    $recurringCharges = $this->mock(RecurringCharges::class);

    if ($forgets) {
        $recurringCharges->shouldReceive('forget')->once()
            ->withArgs(fn (User $forgotten, string $spaceId): bool => $forgotten->is($user) && $spaceId === $account->space_id);
    } else {
        $recurringCharges->shouldNotReceive('forget');
    }

    runSync(new SyncBankingConnectionJob($connection, $fullSync, $trigger), $transactionSync, $balanceSync);
})->with([
    'first sync' => [null, false, BankingSyncTrigger::Connect, true],
    'full sync' => ['2026-01-01', true, BankingSyncTrigger::Command, true],
    'reconnect' => ['2026-01-01', false, BankingSyncTrigger::Reconnect, true],
    'account linked' => ['2026-01-01', false, BankingSyncTrigger::AccountLinked, true],
    'account mapping' => ['2026-01-01', false, BankingSyncTrigger::AccountMapping, true],
    'scheduled' => ['2026-01-01', false, BankingSyncTrigger::Scheduled, false],
    'manual' => ['2026-01-01', false, BankingSyncTrigger::Manual, false],
]);

test('a manual transaction does not move the sync window', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->linked()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    Transaction::factory()->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'transaction_date' => '2025-12-15',
    ]);

    // Hand-entered and dated later than anything the bank has sent. It must not
    // shrink the window, or the bank rows in between are skipped for good.
    Transaction::factory()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'transaction_date' => '2025-12-28',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')
        ->once()
        ->withArgs(fn ($acct, $dateFrom, $dateTo, $strategy) => $dateFrom === '2025-12-12')
        ->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldNotReceive('calculateHistoricalBalances');

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);
});

test('clamps the fetch window to today when the last transaction is in the future', function () {
    Carbon::setTestNow('2026-05-02 12:00:00');

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->linked()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    Transaction::factory()->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'transaction_date' => '2026-05-10',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')
        ->once()
        ->withArgs(function ($acct, $dateFrom, $dateTo, $strategy) {
            return $dateFrom === '2026-04-29' && $dateTo === '2026-05-02';
        })
        ->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldNotReceive('calculateHistoricalBalances');

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);
});

test('an account with bank transactions syncs from the watermark instead of a year back', function () {
    Carbon::setTestNow('2026-05-02 12:00:00');

    $user = User::factory()->onboarded()->create();
    // The broken production state: transactions were already imported but the
    // run never finished, so last_synced_at is still null.
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    Transaction::factory()->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'transaction_date' => '2026-04-28',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')
        ->once()
        ->withArgs(fn ($acct, $dateFrom, $dateTo, $strategy) => $dateFrom === '2026-04-25'
            && $dateTo === '2026-05-02'
            && $strategy === null)
        ->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldReceive('calculateHistoricalBalances')->once();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);
});

test('a bank transaction the user moved forward does not shrink the next window', function () {
    Carbon::setTestNow('2026-05-02 12:00:00');

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transaction = Transaction::factory()->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'transaction_date' => '2026-04-28',
    ]);

    // The payroll case: the bank booked it on the 28th, the user moved it onto
    // next month.
    $transaction->update(['transaction_date' => '2026-05-01']);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')
        ->once()
        // Three days before the date the bank gave the row, not before the date
        // the user moved it to. Rows the bank delivers late are dated around the
        // 28th, and a window starting on the 29th would shut them out for good.
        ->withArgs(fn ($acct, $dateFrom, $dateTo, $strategy) => $dateFrom === '2026-04-25'
            && $dateTo === '2026-05-02')
        ->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldReceive('calculateHistoricalBalances')->once();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);
});

test('a failing balance call does not fail the whole sync', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturnUsing(function () use ($user, $account) {
        Transaction::factory()->enableBanking()->create([
            'user_id' => $user->id,
            'account_id' => $account->id,
        ]);

        return 1;
    });

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once()->andThrow(
        new RequestException(new Illuminate\Http\Client\Response(new Response(500)))
    );
    $balanceSync->shouldNotReceive('calculateHistoricalBalances');

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    $log = BankingSyncLog::query()->latest('created_at')->first();

    expect($connection->status)->toBe(BankingConnectionStatus::Active)
        ->and($connection->last_synced_at)->not->toBeNull()
        ->and($account->transactions()->count())->toBe(1)
        ->and($log->status)->toBe(BankingSyncLogStatus::Success)
        ->and($log->metadata['balance_failed'])->toBe(1)
        // What makes the daily bank-transactions email start working at all: the
        // first kept run sets the cutoff, so nothing already imported is mailed.
        ->and($connection->bank_transactions_email_cutoff_at)->not->toBeNull();
});

test('a rate limited balance call keeps the transactions and still backs off', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturnUsing(function () use ($user, $account) {
        Transaction::factory()->enableBanking()->create([
            'user_id' => $user->id,
            'account_id' => $account->id,
        ]);

        return 1;
    });

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once()->andThrow(
        new RequestException(new Illuminate\Http\Client\Response(new Response(429)))
    );

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    $log = BankingSyncLog::query()->latest('created_at')->first();

    // The transactions were already persisted when the 429 arrived, so the run is
    // the success it was and last_synced_at gets set. The backoff survives on its
    // own: the quota is per consent, and without it the next scheduled runs would
    // keep burning what is left of it.
    expect($connection->status)->toBe(BankingConnectionStatus::Active)
        ->and($connection->last_synced_at)->not->toBeNull()
        ->and($connection->rate_limited_until)->not->toBeNull()
        ->and($connection->rate_limited_until->isFuture())->toBeTrue()
        ->and($account->transactions()->count())->toBe(1)
        ->and($log->status)->toBe(BankingSyncLogStatus::Success)
        ->and($log->metadata['balance_failed'])->toBe(1)
        // What makes the daily bank-transactions email start working at all: the
        // first kept run sets the cutoff, so nothing already imported is mailed.
        ->and($connection->bank_transactions_email_cutoff_at)->not->toBeNull();
});

test('a rate limited balance call stops asking for the remaining accounts', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);

    foreach (['ext-1', 'ext-2'] as $externalId) {
        Account::factory()->connected()->create([
            'user_id' => $user->id,
            'banking_connection_id' => $connection->id,
            'external_account_id' => $externalId,
        ]);
    }

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->twice()->andReturn(2);

    // Exactly once: the allowance is spent for the whole consent, so the second
    // account's balances are not even asked for.
    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once()->andThrow(
        new RequestException(new Illuminate\Http\Client\Response(new Response(429)))
    );
    $balanceSync->shouldNotReceive('calculateHistoricalBalances');

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    $log = BankingSyncLog::query()->latest('created_at')->first();

    expect($connection->status)->toBe(BankingConnectionStatus::Active)
        ->and($connection->last_synced_at)->not->toBeNull()
        ->and($connection->rate_limited_until->isFuture())->toBeTrue()
        ->and($log->status)->toBe(BankingSyncLogStatus::Success)
        ->and($log->metadata['transactions_synced'])->toBe(4)
        ->and($log->metadata['balance_failed'])->toBe(2);
});

test('an expired session during the balance call is not swallowed', function () {
    Mail::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    // Balances are fetched before the transactions pagination, so a consent
    // that has lapsed is known before a single page is requested.
    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->never();

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once()->andThrow(
        new ExpiredBankingSessionException('Reconnect required.')
    );

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();

    expect($connection->status)->toBe(BankingConnectionStatus::Expired);
});

/**
 * One run whose balance call the bank refuses with `$status`, while the
 * provider reports `$session` for the connection's consent.
 *
 * @param  array<string, mixed>|Throwable  $session
 */
function syncWithRefusedBalances(int $status, array|Throwable $session): BankingConnection
{
    Mail::fake();

    $connection = enableBankingConnectionWithAccounts(1);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once()->andThrow(new EnableBankingAppAuthenticationException(
        $status,
        'balances',
        '/accounts/{id}/balances',
        new RequestException(new Illuminate\Http\Client\Response(new Response($status))),
    ));
    $balanceSync->shouldReceive('calculateHistoricalBalances')->andReturnNull();

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andReturn(2);

    $provider = Mockery::mock(BankingProviderInterface::class);
    $lookup = $provider->shouldReceive('getSession')->with($connection->session_id);
    $session instanceof Throwable ? $lookup->andThrow($session) : $lookup->andReturn($session);
    app()->instance(BankingProviderInterface::class, $provider);

    runSync(new SyncBankingConnectionJob($connection), $transactionSync, $balanceSync);

    return $connection->refresh();
}

test('a balance call refused with an auth error expires a consent the session no longer authorizes', function (int $status) {
    $connection = syncWithRefusedBalances($status, ['status' => 'CLOSED', 'accounts' => ['ext-1']]);

    expect($connection->status)->toBe(BankingConnectionStatus::Expired)
        ->and($connection->broken_at)->not->toBeNull();

    Mail::assertQueued(BankingConnectionActionRequiredEmail::class);
})->with([
    'unauthorized' => [401],
    'forbidden' => [403],
]);

test('a balance call refused with an auth error stays a warning while the session is not known to be gone', function (int $status, array|Throwable $session) {
    $connection = syncWithRefusedBalances($status, $session);

    expect($connection->status)->toBe(BankingConnectionStatus::Active)
        ->and($connection->last_synced_at->isToday())->toBeTrue();

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
})->with([
    'unauthorized' => [401],
    'forbidden' => [403],
])->with([
    'the session is still authorized' => [['status' => 'AUTHORIZED', 'accounts' => ['ext-1']]],
    'the session cannot be read' => [new RuntimeException('EnableBanking did not respond.')],
]);

/**
 * Sync logs for runs that got nothing out of the bank, the way a consent Trade
 * Republic stopped honouring logged them: every one a success.
 */
function seedSilentRuns(BankingConnection $connection, int $count, BankingSyncTrigger $trigger = BankingSyncTrigger::Scheduled): void
{
    for ($i = $count; $i >= 1; $i--) {
        BankingSyncLog::create([
            'banking_connection_id' => $connection->id,
            'status' => BankingSyncLogStatus::Success,
            'attempt' => 1,
            'metadata' => [
                'trigger' => $trigger->value,
                'transactions_synced' => 0,
                'balance_failed' => 1,
                'served_nothing' => true,
            ],
            'created_at' => now()->subHours(6 * $i),
        ]);
    }
}

/**
 * One run on a single-account connection whose balance call either fails with
 * the opaque connector error a dead Trade Republic consent answers with, or
 * works, and whose transactions call returns nothing.
 */
function runQuietSync(BankingConnection $connection, bool $balancesWork): void
{
    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('calculateHistoricalBalances')->andReturnNull();
    $balanceSync->shouldReceive('sync')->andReturnUsing(function (Account $account) use ($balancesWork): void {
        // Like the real service: an unlinked account is never asked for its balances.
        if ($balancesWork || $account->external_account_id === null) {
            return;
        }

        throw new TransientBankingProviderException(
            'EnableBanking bank connector failed while fetching account balances.',
            provider: 'enablebanking',
            statusCode: 400,
            providerCode: 'ASPSP_ERROR',
            operation: 'balances',
        );
    });

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andReturn(0);

    runSync(new SyncBankingConnectionJob($connection), $transactionSync, $balanceSync);
}

test('a consent that served nothing for two days of scheduled runs is expired', function () {
    Mail::fake();

    $connection = enableBankingConnectionWithAccounts(1);
    seedSilentRuns($connection, 7);

    runQuietSync($connection, balancesWork: false);

    $connection->refresh();

    expect($connection->status)->toBe(BankingConnectionStatus::Expired)
        ->and($connection->broken_at)->not->toBeNull()
        ->and(BankingConnection::query()->awaitingReconnectReminder()->whereKey($connection->id)->exists())->toBeTrue();

    Mail::assertQueued(BankingConnectionActionRequiredEmail::class);
});

test('an unlinked account does not hide a consent that serves nothing', function () {
    Mail::fake();

    $connection = enableBankingConnectionWithAccounts(2);
    $connection->accounts()->where('external_account_id', 'ext-2')->update(['external_account_id' => null]);
    seedSilentRuns($connection, 7);

    runQuietSync($connection, balancesWork: false);

    expect($connection->refresh()->status)->toBe(BankingConnectionStatus::Expired);
});

test('a run that served nothing is recorded as such and kept while the streak is short', function () {
    Mail::fake();

    $connection = enableBankingConnectionWithAccounts(1);
    seedSilentRuns($connection, 6);

    runQuietSync($connection, balancesWork: false);

    $log = BankingSyncLog::query()->latest('created_at')->first();

    expect($connection->refresh()->status)->toBe(BankingConnectionStatus::Active)
        ->and($log->status)->toBe(BankingSyncLogStatus::Success)
        ->and($log->metadata['served_nothing'])->toBeTrue();

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
});

test('a quiet account whose balances still work is not expired', function () {
    Mail::fake();

    $connection = enableBankingConnectionWithAccounts(1);
    seedSilentRuns($connection, 7);

    runQuietSync($connection, balancesWork: true);

    $log = BankingSyncLog::query()->latest('created_at')->first();

    expect($connection->refresh()->status)->toBe(BankingConnectionStatus::Active)
        ->and($log->metadata['served_nothing'])->toBeFalse();

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
});

test('only an unbroken streak of scheduled runs expires the consent', function (Closure $seed) {
    Mail::fake();

    $connection = enableBankingConnectionWithAccounts(1);
    $seed($connection);

    runQuietSync($connection, balancesWork: false);

    expect($connection->refresh()->status)->toBe(BankingConnectionStatus::Active);

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
})->with([
    'manual runs do not count' => [fn (BankingConnection $connection) => seedSilentRuns($connection, 7, BankingSyncTrigger::Manual)],
    'a run that got data breaks the streak' => [function (BankingConnection $connection): void {
        seedSilentRuns($connection, 7);
        BankingSyncLog::query()->where('banking_connection_id', $connection->id)->oldest('created_at')->first()
            ->update(['metadata' => ['trigger' => 'scheduled', 'transactions_synced' => 3, 'served_nothing' => false]]);
    }],
    'a failed run breaks the streak' => [function (BankingConnection $connection): void {
        seedSilentRuns($connection, 7);
        BankingSyncLog::query()->where('banking_connection_id', $connection->id)->latest('created_at')->first()
            ->update(['status' => BankingSyncLogStatus::Failed]);
    }],
    'a reconnect since breaks the streak' => [function (BankingConnection $connection): void {
        seedSilentRuns($connection, 7);
        BankingSyncLog::create([
            'banking_connection_id' => $connection->id,
            'status' => BankingSyncLogStatus::Success,
            'attempt' => 1,
            'metadata' => ['trigger' => BankingSyncTrigger::Reconnect->value, 'transactions_synced' => 0],
            'created_at' => now()->subHour(),
        ]);
    }],
    'the expiry itself breaks the streak' => [function (BankingConnection $connection): void {
        seedSilentRuns($connection, 7);
        BankingSyncLog::create([
            'banking_connection_id' => $connection->id,
            'status' => BankingSyncLogStatus::Skipped,
            'attempt' => 1,
            'metadata' => ['trigger' => BankingSyncTrigger::Scheduled->value, 'reason' => 'expired'],
            'created_at' => now()->subHour(),
        ]);
    }],
    'runs older than the window do not count' => [function (BankingConnection $connection): void {
        seedSilentRuns($connection, 7);
        BankingSyncLog::query()->where('banking_connection_id', $connection->id)->oldest('created_at')->first()
            ->update(['created_at' => now()->subDays(4)]);
    }],
    'runs logged before the flag existed do not count' => [function (BankingConnection $connection): void {
        seedSilentRuns($connection, 7);
        BankingSyncLog::query()->where('banking_connection_id', $connection->id)->get()
            ->each(fn (BankingSyncLog $log) => $log->update(['metadata' => ['trigger' => 'scheduled', 'transactions_synced' => 0, 'balance_failed' => 1]]));
    }],
]);

test('an account without bank transactions still pulls a year with the longest strategy', function () {
    Carbon::setTestNow('2026-05-02 12:00:00');

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')
        ->once()
        ->withArgs(fn ($acct, $dateFrom, $dateTo, $strategy) => $dateFrom === '2025-05-02'
            && $dateTo === '2026-05-02'
            && $strategy === 'longest')
        ->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldReceive('calculateHistoricalBalances')->once();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);
});

test('mixed linked and new accounts in same connection', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);

    $newAccount = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-new',
    ]);

    $linkedAccount = Account::factory()->linked()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-linked',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->twice()->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->twice();
    $balanceSync->shouldReceive('calculateHistoricalBalances')
        ->once()
        ->with(Mockery::on(fn ($acct) => $acct->id === $newAccount->id));

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);
});

test('every account reaches the transaction sync with its connection already loaded', function () {
    $connection = enableBankingConnectionWithAccounts(2);

    // The transaction sync reads the connection country off each account; a
    // lazy load there would cost one query per account.
    $connectionLoaded = [];
    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->twice()->andReturnUsing(function (Account $account) use (&$connectionLoaded) {
        $connectionLoaded[] = $account->relationLoaded('bankingConnection');

        return 0;
    });

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->twice();

    runSync(new SyncBankingConnectionJob($connection), $transactionSync, $balanceSync);

    expect($connectionLoaded)->toBe([true, true]);
});

test('sends email when new transactions are synced on subsequent sync', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $bank = Bank::factory()->create(['name' => 'Test Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
        'bank_id' => $bank->id,
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturn(5);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    Queue::assertPushed(SendDailyBankTransactionsSyncedEmailJob::class, function ($job) use ($user) {
        return $job->user->is($user)
            && $job->reportDate === now()->toDateString();
    });
});

test('does not send email on first sync', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $bank = Bank::factory()->create(['name' => 'Test Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
        'bank_id' => $bank->id,
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturn(10);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldReceive('calculateHistoricalBalances')->once();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    Queue::assertNotPushed(SendDailyBankTransactionsSyncedEmailJob::class);

    $connection->refresh();

    expect($connection->bank_transactions_email_cutoff_at)->not->toBeNull();
});

test('first sync cutoff excludes transactions imported during onboarding from later email reports', function () {
    Mail::fake();

    test()->travelTo(Carbon::parse('2026-04-15 09:00:00'));

    $user = User::factory()->onboarded()->create();
    $bank = Bank::factory()->create(['name' => 'Silent Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
        'bank_id' => $bank->id,
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturnUsing(function () use ($user, $account) {
        test()->travelTo(Carbon::parse('2026-04-15 09:05:00'));

        Transaction::factory()->count(3)->enableBanking()->create([
            'user_id' => $user->id,
            'account_id' => $account->id,
            'created_at' => now(),
            'updated_at' => now(),
        ]);

        return 3;
    });

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldReceive('calculateHistoricalBalances')->once();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();

    expect($connection->bank_transactions_email_cutoff_at)
        ->not->toBeNull()
        ->and($connection->bank_transactions_email_cutoff_at->greaterThanOrEqualTo(
            $account->transactions()->latest('created_at')->first()->created_at,
        ))->toBeTrue();

    test()->travelTo(Carbon::parse('2026-04-16 08:00:00'));

    $emailJob = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $emailJob->handle();

    Mail::assertNothingQueued();
});

test('schedules daily bank sync email check when subsequent sync imports zero new transactions', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    Queue::assertPushed(SendDailyBankTransactionsSyncedEmailJob::class);
});

test('daily bank sync email job sends pending transactions once per day', function () {
    Mail::fake();

    test()->travelTo(Carbon::parse('2026-04-15 09:00:00'));

    $user = User::factory()->onboarded()->create();
    $bankA = Bank::factory()->create(['name' => 'Bank A']);
    $bankB = Bank::factory()->create(['name' => 'Bank B']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $accountA = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bankA->id,
    ]);
    $accountB = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bankB->id,
    ]);

    Transaction::factory()->count(2)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $accountA->id,
        'created_at' => now()->subMinutes(10),
        'updated_at' => now()->subMinutes(10),
    ]);
    Transaction::factory()->create([
        'user_id' => $user->id,
        'account_id' => $accountB->id,
        'source' => TransactionSource::EnableBanking,
        'created_at' => now()->subMinutes(5),
        'updated_at' => now()->subMinutes(5),
    ]);

    $job = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $job->handle();

    Mail::assertQueued(BankTransactionsSyncedEmail::class, function ($mail) use ($user) {
        return $mail->totalTransactions === 3
            && $mail->transactionsPerBank === ['Bank A' => 2, 'Bank B' => 1]
            && $mail->hasTo($user->email);
    });

    expect(UserMailLog::query()
        ->where('user_id', $user->id)
        ->where('email_type', DripEmailType::BankTransactionsSynced)
        ->where('email_identifier', '2026-04-15')
        ->exists())->toBeTrue();

    $job->handle();

    Mail::assertQueued(BankTransactionsSyncedEmail::class, 1);
});

test('daily bank sync email job does not send when user disabled the notification', function () {
    Mail::fake();

    test()->travelTo(Carbon::parse('2026-04-15 09:00:00'));

    $user = User::factory()->onboarded()->create();
    $user->setting()->create(['notify_on_bank_transactions_synced' => false]);
    $bank = Bank::factory()->create(['name' => 'Opted Out Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bank->id,
    ]);

    Transaction::factory()->count(2)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subMinutes(10),
        'updated_at' => now()->subMinutes(10),
    ]);

    $job = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $job->handle();

    Mail::assertNothingQueued();
    expect(UserMailLog::query()->count())->toBe(0);
});

test('daily bank sync email job releases during quiet hours in user timezone', function () {
    Mail::fake();

    test()->travelTo(Carbon::parse('2026-04-15 04:00:00', 'UTC'));

    $user = User::factory()->onboarded()->create(['timezone' => 'Europe/Madrid']);
    $bank = Bank::factory()->create(['name' => 'Quiet Hours Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bank->id,
    ]);

    Transaction::factory()->count(2)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subHour(),
        'updated_at' => now()->subHour(),
    ]);

    $job = (new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString()))->withFakeQueueInteractions();
    $job->handle();

    $job->assertReleased(delay: 7200);

    Mail::assertNothingQueued();
    expect(UserMailLog::query()->count())->toBe(0);
});

test('daily bank sync email job releases until 08:00 local, including on DST change days', function (string $utcNow, int $expectedDelay) {
    Mail::fake();

    test()->travelTo(Carbon::parse($utcNow, 'UTC'));

    $user = User::factory()->onboarded()->create(['timezone' => 'Europe/Madrid']);
    $account = Account::factory()->connected()->create(['user_id' => $user->id]);

    Transaction::factory()->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subHour(),
        'updated_at' => now()->subHour(),
    ]);

    $job = (new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString()))->withFakeQueueInteractions();
    $job->handle();

    $job->assertReleased(delay: $expectedDelay);
    expect(now()->addSeconds($expectedDelay)->setTimezone('Europe/Madrid')->format('H:i'))->toBe('08:00');

    Mail::assertNothingQueued();
})->with([
    'autumn change, 07:00 local' => ['2026-10-25 06:00:30', 3570],
    'night before autumn change, 23:30 local' => ['2026-10-24 21:30:00', 34200],
    'spring change, 07:30 local' => ['2027-03-28 05:30:00', 1800],
    'regular day, 23:30 local' => ['2026-04-15 21:30:00', 30600],
]);

test('daily bank sync email job sends at first allowed local hour for user timezone', function () {
    Mail::fake();

    test()->travelTo(Carbon::parse('2026-04-15 02:15:00', 'UTC'));

    $user = User::factory()->onboarded()->create(['timezone' => 'Asia/Kathmandu']);
    $bank = Bank::factory()->create(['name' => 'Allowed Hours Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bank->id,
    ]);

    Transaction::factory()->count(3)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subHour(),
        'updated_at' => now()->subHour(),
    ]);

    $job = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $job->handle();

    Mail::assertQueued(BankTransactionsSyncedEmail::class, function ($mail) use ($user) {
        return $mail->totalTransactions === 3
            && $mail->transactionsPerBank === ['Allowed Hours Bank' => 3]
            && $mail->hasTo($user->email);
    });

    expect(UserMailLog::query()
        ->where('user_id', $user->id)
        ->where('email_type', DripEmailType::BankTransactionsSynced)
        ->where('email_identifier', '2026-04-15')
        ->exists())->toBeTrue();
});

test('daily bank sync email job ignores quiet hours when user timezone is missing', function () {
    Mail::fake();

    test()->travelTo(Carbon::parse('2026-04-15 02:00:00', 'UTC'));

    $user = User::factory()->onboarded()->create(['timezone' => null]);
    $bank = Bank::factory()->create(['name' => 'Timezone Fallback Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bank->id,
    ]);

    Transaction::factory()->count(2)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subHour(),
        'updated_at' => now()->subHour(),
    ]);

    $job = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $job->handle();

    Mail::assertQueued(BankTransactionsSyncedEmail::class, function ($mail) use ($user) {
        return $mail->totalTransactions === 2
            && $mail->transactionsPerBank === ['Timezone Fallback Bank' => 2]
            && $mail->hasTo($user->email);
    });
});

test('daily bank sync email job deduplicates per user local day', function () {
    Mail::fake();

    test()->travelTo(Carbon::parse('2026-04-15 00:30:00', 'UTC'));

    $user = User::factory()->onboarded()->create(['timezone' => 'America/Los_Angeles']);
    $bank = Bank::factory()->create(['name' => 'Local Day Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bank->id,
    ]);

    Transaction::factory()->count(2)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subMinutes(15),
        'updated_at' => now()->subMinutes(15),
    ]);

    UserMailLog::create([
        'user_id' => $user->id,
        'email_type' => DripEmailType::BankTransactionsSynced,
        'email_identifier' => '2026-04-14',
        'sent_at' => Carbon::parse('2026-04-14 18:00:00', 'UTC'),
    ]);

    $job = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $job->handle();

    Mail::assertNothingQueued();
});

test('daily bank sync email job sends unreported transactions next day even when current sync imported none', function () {
    Mail::fake();

    $user = User::factory()->onboarded()->create();
    $bank = Bank::factory()->create(['name' => 'Test Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDays(2),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bank->id,
    ]);

    test()->travelTo(Carbon::parse('2026-04-15 18:00:00'));

    Transaction::factory()->count(4)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subHour(),
        'updated_at' => now()->subHour(),
    ]);

    test()->travelTo(Carbon::parse('2026-04-16 08:00:00'));

    $job = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $job->handle();

    Mail::assertQueued(BankTransactionsSyncedEmail::class, function ($mail) {
        return $mail->totalTransactions === 4
            && $mail->transactionsPerBank === ['Test Bank' => 4];
    });
});

test('daily bank sync email job skips transactions imported during silent first sync', function () {
    Mail::fake();

    test()->travelTo(Carbon::parse('2026-04-15 09:00:00'));

    $user = User::factory()->onboarded()->create();
    $bank = Bank::factory()->create(['name' => 'Silent Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDays(2),
        'bank_transactions_email_cutoff_at' => now()->subHour(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bank->id,
    ]);

    Transaction::factory()->count(3)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subHours(2),
        'updated_at' => now()->subHours(2),
    ]);

    test()->travelTo(Carbon::parse('2026-04-16 08:00:00'));

    $job = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $job->handle();

    Mail::assertNothingQueued();
});

test('daily bank sync email job only reports transactions created after silent first sync cutoff', function () {
    Mail::fake();

    test()->travelTo(Carbon::parse('2026-04-15 09:00:00'));

    $user = User::factory()->onboarded()->create();
    $bank = Bank::factory()->create(['name' => 'Mixed Bank']);
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDays(2),
        'bank_transactions_email_cutoff_at' => now()->subHour(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'bank_id' => $bank->id,
    ]);

    Transaction::factory()->count(2)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subHours(2),
        'updated_at' => now()->subHours(2),
    ]);

    Transaction::factory()->count(4)->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'created_at' => now()->subMinutes(15),
        'updated_at' => now()->subMinutes(15),
    ]);

    test()->travelTo(Carbon::parse('2026-04-16 08:00:00'));

    $job = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $job->handle();

    Mail::assertQueued(BankTransactionsSyncedEmail::class, function ($mail) use ($user) {
        return $mail->totalTransactions === 4
            && $mail->transactionsPerBank === ['Mixed Bank' => 4]
            && $mail->hasTo($user->email);
    });
});

test('daily bank sync email job skips when no pending transactions', function () {
    Mail::fake();

    $user = User::factory()->onboarded()->create();

    UserMailLog::create([
        'user_id' => $user->id,
        'email_type' => DripEmailType::BankTransactionsSynced,
        'email_identifier' => now()->subDay()->toDateString(),
        'sent_at' => now()->subDay(),
    ]);

    $job = new SendDailyBankTransactionsSyncedEmailJob($user, now()->toDateString());
    $job->handle();

    Mail::assertNothingQueued();
});

test('indexa capital sync only syncs balances, not transactions', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->indexaCapital()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'IC-001',
    ]);

    Http::fake([
        'api.indexacapital.com/accounts/IC-001/performance' => Http::response([
            'portfolios' => [
                ['date' => '2026-02-18', 'total_amount' => 10000.00, 'cash_amount' => 0, 'instruments_amount' => 10000.00],
            ],
        ]),
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldNotReceive('sync');

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldNotReceive('sync');

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    expect($connection->last_synced_at)->not->toBeNull();
    expect($account->balances()->count())->toBe(1);
});

/**
 * An API-key connection, last synced yesterday, of an EUR user with one linked
 * EUR account under the given external id.
 *
 * @param  string  $state  The BankingConnectionFactory state naming the provider.
 * @param  array<string, mixed>  $attributes
 */
function apiKeyConnectionWithAccount(string $state, string $externalAccountId, array $attributes = []): BankingConnection
{
    $user = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $connection = BankingConnection::factory()->{$state}()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
        ...$attributes,
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => $externalAccountId,
        'currency_code' => 'EUR',
    ]);

    return $connection;
}

/**
 * The balance-only providers whose connections are API keys rather than a
 * time-limited consent: the factory state, its account's external id, and
 * the faked responses of an uneventful sync.
 */
dataset('balance-only api key syncs', [
    'indexa capital' => ['indexaCapital', 'IC-001', fn () => [
        'api.indexacapital.com/accounts/IC-001/performance' => Http::response([
            'portfolios' => [
                ['date' => '2026-02-18', 'total_amount' => 10000.00, 'cash_amount' => 0, 'instruments_amount' => 10000.00],
            ],
        ]),
    ]],
    'bitpanda' => ['bitpanda', 'bitpanda-portfolio', fn () => [
        'api.bitpanda.com/v1/wallets' => Http::response(['data' => []]),
        'api.bitpanda.com/v1/fiatwallets/transactions*' => Http::response(['data' => []]),
        'api.bitpanda.com/v1/fiatwallets' => Http::response(['data' => []]),
        'api.bitpanda.com/v1/ticker' => Http::response([]),
    ]],
]);

test('api key connections do not expire', function (string $state, string $externalAccountId, Closure $responses) {
    $connection = apiKeyConnectionWithAccount($state, $externalAccountId, [
        'status' => BankingConnectionStatus::Active,
        'valid_until' => now()->subDay(),
    ]);

    Http::fake($responses());

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, Mockery::mock(TransactionSyncService::class), Mockery::mock(BalanceSyncService::class));

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
    expect($connection->last_synced_at)->not->toBeNull();
})->with('balance-only api key syncs');

test('api key syncs do not send email', function (string $state, string $externalAccountId, Closure $responses) {
    Mail::fake();

    $connection = apiKeyConnectionWithAccount($state, $externalAccountId);

    Http::fake($responses());

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, Mockery::mock(TransactionSyncService::class), Mockery::mock(BalanceSyncService::class));

    Mail::assertNothingQueued();
})->with('balance-only api key syncs');

test('interactive brokers sync stores NAV balances through the real factory', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->interactiveBrokers()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'U1234567',
        'currency_code' => 'USD',
    ]);

    $sendXml = '<FlexStatementResponse><Status>Success</Status><ReferenceCode>999</ReferenceCode></FlexStatementResponse>';
    $statementXml = '<FlexQueryResponse queryName="Whisper" type="AF"><FlexStatements count="1">'
        .'<FlexStatement accountId="U1234567"><AccountInformation accountId="U1234567" currency="USD" />'
        .'<EquitySummaryInBase><EquitySummaryByReportDateInBase reportDate="20250115" cash="0" total="12345.67" /></EquitySummaryInBase>'
        .'</FlexStatement></FlexStatements></FlexQueryResponse>';

    Http::fake([
        '*SendRequest*' => Http::response($sendXml),
        '*GetStatement*' => Http::response($statementXml),
    ]);

    $job = new SyncBankingConnectionJob($connection);
    runSync($job);

    $connection->refresh();
    expect($connection->last_synced_at)->not->toBeNull();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
    expect($account->balances()->first()->balance)->toBe(1234567);
});

test('binance first sync gets current balance immediately and dispatches historical job', function () {
    Queue::fake(SyncBinanceHistoricalBalancesJob::class);

    $user = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $connection = BankingConnection::factory()->binance()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'binance-portfolio',
        'currency_code' => 'EUR',
    ]);

    Http::fake([
        'api.binance.com/sapi/v1/capital/deposit/hisrec*' => Http::response([]),
        'api.binance.com/sapi/v1/capital/withdraw/history*' => Http::response([]),
        'api.binance.com/api/v3/account*' => Http::response([
            'balances' => [
                ['asset' => 'BTC', 'free' => '1.0', 'locked' => '0.0'],
            ],
        ]),
        'api.binance.com/api/v3/ticker/price' => Http::response([
            ['symbol' => 'BTCEUR', 'price' => '50000.00'],
        ]),
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $balanceSync = Mockery::mock(BalanceSyncService::class);

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    expect($account->balances()->count())->toBe(1);
    expect($account->balances()->first()->balance)->toBe(5000000);

    Queue::assertPushed(SyncBinanceHistoricalBalancesJob::class, function ($job) use ($account) {
        return $job->account->id === $account->id
            && $job->delay !== null;
    });
});

test('binance subsequent sync does not dispatch historical job', function () {
    Mail::fake();
    Queue::fake(SyncBinanceHistoricalBalancesJob::class);

    $user = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $connection = BankingConnection::factory()->binance()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'binance-portfolio',
        'currency_code' => 'EUR',
    ]);

    Http::fake([
        'api.binance.com/sapi/v1/capital/deposit/hisrec*' => Http::response([]),
        'api.binance.com/sapi/v1/capital/withdraw/history*' => Http::response([]),
        'api.binance.com/sapi/v1/accountSnapshot*' => Http::response(['snapshotVos' => []]),
        'api.binance.com/api/v3/account*' => Http::response([
            'balances' => [
                ['asset' => 'BTC', 'free' => '1.0', 'locked' => '0.0'],
            ],
        ]),
        'api.binance.com/api/v3/ticker/price' => Http::response([
            ['symbol' => 'BTCEUR', 'price' => '50000.00'],
        ]),
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $balanceSync = Mockery::mock(BalanceSyncService::class);

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    Mail::assertNothingQueued();
});

test('fullSync flag forces first-sync behavior on already-synced connection', function () {
    Carbon::setTestNow('2026-05-02 12:00:00');

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    // --full is the operator remedy for a gap in the history, so it must beat
    // the watermark that would otherwise keep the window to a few days.
    Transaction::factory()->enableBanking()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'transaction_date' => '2026-04-28',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')
        ->once()
        ->withArgs(fn ($acct, $dateFrom, $dateTo, $strategy) => $dateFrom === '2025-05-02' && $strategy === 'longest')
        ->andReturn(0);

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldReceive('calculateHistoricalBalances')->once();

    $job = new SyncBankingConnectionJob($connection, fullSync: true);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();

    expect($connection->bank_transactions_email_cutoff_at)->not->toBeNull();
});

test('bitpanda sync calls balance sync service and updates last_synced_at', function () {
    $user = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $connection = BankingConnection::factory()->bitpanda()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'bitpanda-portfolio',
        'currency_code' => 'EUR',
    ]);

    Http::fake([
        'api.bitpanda.com/v1/wallets' => Http::response([
            'data' => [
                [
                    'type' => 'wallet',
                    'attributes' => [
                        'cryptocoin_id' => '1',
                        'cryptocoin_symbol' => 'BTC',
                        'balance' => '0.50000000',
                        'is_default' => true,
                        'name' => 'BTC wallet',
                        'deleted' => false,
                    ],
                    'id' => 'wallet-uuid-1',
                ],
            ],
        ]),
        'api.bitpanda.com/v1/fiatwallets/transactions*' => Http::response(['data' => []]),
        'api.bitpanda.com/v1/fiatwallets' => Http::response([
            'data' => [
                [
                    'type' => 'fiat_wallet',
                    'attributes' => [
                        'fiat_id' => '1',
                        'fiat_symbol' => 'EUR',
                        'balance' => '200.00000000',
                        'name' => 'EUR Wallet',
                    ],
                    'id' => 'fiat-wallet-uuid-1',
                ],
            ],
        ]),
        'api.bitpanda.com/v1/ticker' => Http::response([
            'BTC' => ['EUR' => '50000.00'],
        ]),
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldNotReceive('sync');

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldNotReceive('sync');

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    expect($connection->last_synced_at)->not->toBeNull();
    expect($account->balances()->count())->toBe(1);
});

test('kraken sync stores the portfolio and invested amount and advances the ledger cursor', function () {
    $user = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $connection = BankingConnection::factory()->kraken()->create([
        'user_id' => $user->id,
        'last_synced_at' => null,
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'kraken-portfolio',
        'currency_code' => 'EUR',
    ]);

    Http::fake([
        'api.kraken.com/0/public/Ticker' => Http::response(['error' => [], 'result' => ['XXBTZEUR' => ['c' => ['50000.0', '1']]]]),
        'api.kraken.com/0/private/Balance' => Http::response(['error' => [], 'result' => ['XXBT' => '0.5', 'ZEUR' => '200.0']]),
        'api.kraken.com/0/private/Ledgers' => Http::sequence()
            ->push(['error' => [], 'result' => ['count' => 1, 'ledger' => [
                'L1' => ['refid' => 'R1', 'time' => 1_700_000_000.25, 'type' => 'deposit', 'subtype' => '', 'asset' => 'ZEUR', 'amount' => '1000.0', 'fee' => '0'],
            ]]])
            ->push(['error' => [], 'result' => ['count' => 0, 'ledger' => []]]),
    ]);

    runSync(new SyncBankingConnectionJob($connection));

    $connection->refresh();
    $balance = $account->balances()->sole();

    expect($connection->last_synced_at)->not->toBeNull()
        ->and($connection->ledger_synced_until->getTimestamp())->toBe(1_700_000_001)
        ->and($balance->balance)->toBe(2_520_000)
        ->and($balance->invested_amount)->toBe(100_000);
});

/**
 * Each API-key provider answering a scheduled sync with a rejection of its
 * credentials: the connection factory state, its account's external id, and
 * the faked responses.
 */
dataset('api key auth failures', [
    'binance 403' => ['binance', 'binance-portfolio', fn () => [
        'api.binance.com/*' => Http::response(['error' => 'Forbidden'], 403),
    ]],
    'indexa capital 401' => ['indexaCapital', 'IC-001', fn () => [
        'api.indexacapital.com/*' => Http::response(['error' => 'Unauthorized'], 401),
    ]],
    'interactive brokers invalid token' => ['interactiveBrokers', 'U1234567', fn () => [
        '*SendRequest*' => Http::response('<FlexStatementResponse><Status>Fail</Status><ErrorCode>1015</ErrorCode><ErrorMessage>Invalid token.</ErrorMessage></FlexStatementResponse>'),
    ]],
    'kraken permission denied' => ['kraken', 'kraken-portfolio', fn () => [
        'api.kraken.com/0/public/Ticker' => Http::response(['error' => [], 'result' => []]),
        'api.kraken.com/0/private/*' => Http::response(['error' => ['EGeneral:Permission denied']]),
    ]],
]);

test('a rejected api key fails the job on its first attempt and emails the user', function (string $state, string $externalAccountId, Closure $responses) {
    Mail::fake();

    $connection = apiKeyConnectionWithAccount($state, $externalAccountId);

    Http::fake($responses());

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $balanceSync = Mockery::mock(BalanceSyncService::class);

    // Attempt 1 of 3: a rejected key will not recover on retry, so the user
    // hears about it straight away.
    $job = syncJobOnAttempt($connection, 1);
    $job->job->shouldReceive('fail')->once();

    try {
        runSync($job, $transactionSync, $balanceSync);
    } catch (RequestException) {
        // Expected for auth failures after manually failing the job.
    }

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->error_message)->toContain('Authentication failed')
        ->and($connection->consecutive_sync_failures)->toBe(SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES + 1);

    expect($connection->action_required_reason)->toBe(BankingConnectionActionReason::AuthFailed)
        ->and($connection->requiresUserAction())->toBeTrue()
        ->and($connection->userAction())->toBe(BankingConnectionUserAction::UpdateCredentials);

    Mail::assertQueued(BankingConnectionActionRequiredEmail::class, function ($mail) use ($connection) {
        return $mail->hasTo($connection->user->email)
            && $mail->bankingConnection->id === $connection->id
            && $mail->reason === BankingConnectionActionReason::AuthFailed;
    });
})->with('api key auth failures');

test('does not email the user when the provider is down', function () {
    Mail::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->indexaCapital()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    $account = Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'IC-001',
    ]);

    Http::fake([
        'api.indexacapital.com/*' => Http::response(['error' => 'Server Error'], 500),
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $balanceSync = Mockery::mock(BalanceSyncService::class);

    $job = finalAttemptJobFor($connection);

    try {
        runSync($job, $transactionSync, $balanceSync);
    } catch (Throwable) {
        // Expected
    }

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
});

test('an enablebanking connection refused for a reason the bank does not name is not handed to the user', function () {
    Mail::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'provider' => 'enablebanking',
        'last_synced_at' => now()->subDay(),
        'consecutive_sync_failures' => 0,
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    // The user's own refusals are classified before this point (expired
    // session, PSU action), so what is left is our app credentials: a
    // reconnect would not fix it, and with a broken key every user would get
    // the email in one cycle.
    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andThrow(new EnableBankingAppAuthenticationException(
        401,
        'transactions',
        '/accounts/{id}/transactions',
        new RequestException(new Illuminate\Http\Client\Response(new Response(401))),
    ));

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->andReturnNull();
    $balanceSync->shouldReceive('calculateHistoricalBalances')->andReturnNull();

    $job = finalAttemptJobFor($connection);
    $job->job->shouldNotReceive('fail');

    expect(fn () => runSync($job, $transactionSync, $balanceSync))
        ->toThrow(EnableBankingAppAuthenticationException::class);

    $connection->refresh();

    expect($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->action_required_reason)->toBeNull()
        ->and($connection->requiresUserAction())->toBeFalse()
        ->and($connection->consecutive_sync_failures)->toBe(0);

    Mail::assertNotQueued(BankingConnectionActionRequiredEmail::class);
});

test('failed sync job marks active connection as error so onboarding can continue', function () {
    $connection = BankingConnection::factory()->create([
        'status' => BankingConnectionStatus::Active,
        'last_synced_at' => null,
        'consecutive_sync_failures' => 0,
    ]);

    $job = new SyncBankingConnectionJob($connection);
    $job->failed(new RuntimeException('Provider request timed out.'));

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Error);
    expect($connection->last_synced_at)->toBeNull();
    expect($connection->error_message)->toBe('The sync did not finish. We will try again later.');
    // A job killed from the outside says nothing about the connection, so it no
    // longer spends a scheduled retry.
    expect($connection->consecutive_sync_failures)->toBe(0);
});

test('rate limit error sets backoff window without erroring connection', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andThrow(
        new RequestException(
            new Illuminate\Http\Client\Response(
                new Response(429)
            )
        )
    );

    $balanceSync = Mockery::mock(BalanceSyncService::class);

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
    expect($connection->rate_limited_until)->not->toBeNull();
    expect($connection->rate_limited_until->isFuture())->toBeTrue();
});

test('a spent access allowance backs off until the day rolls over', function (string $message) {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $response = new Response(429, ['Content-Type' => 'application/json'], json_encode([
        'code' => 429,
        'message' => $message,
    ]));

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andThrow(
        new RequestException(new Illuminate\Http\Client\Response($response))
    );

    $balanceSync = Mockery::mock(BalanceSyncService::class);

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    $expected = now()->utc()->addDay()->startOfDay();
    expect($connection->rate_limited_until)->not->toBeNull();
    expect($connection->rate_limited_until->equalTo($expected))->toBeTrue();
})->with([
    'Daily PSU not present consultation limit has been exceeded',
    'Maximum daily access exceeded',
    '[HUB046] Allowed number of accesses exceeded for consent.',
    'Access exceeded',
    'The access on the account has been exceeding the consented multiplicity per day.',
    'CLO03941 - Operación no disponible. Has superado el número máximo de accesos.',
    'CLO03941 - Operació no disponible. Has superat el nombre màxim d’accessos.',
]);

test('rate limit backoff honours Retry-After header', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $response = new Response(429, ['Retry-After' => '1800'], '{}');

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andThrow(
        new RequestException(new Illuminate\Http\Client\Response($response))
    );

    $balanceSync = Mockery::mock(BalanceSyncService::class);

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    expect($connection->rate_limited_until)->not->toBeNull();
    expect($connection->rate_limited_until->diffInMinutes(now(), true))->toBeGreaterThanOrEqual(29)
        ->toBeLessThanOrEqual(31);
});

test('rate limited connection is skipped without calling provider', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
        'rate_limited_until' => now()->addHour(),
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldNotReceive('sync');
    $balanceSync = Mockery::mock(BalanceSyncService::class);

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
});

test('successful sync clears rate_limited_until', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'last_synced_at' => now()->subDay(),
        'rate_limited_until' => now()->subMinute(),
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andReturn(0);
    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->andReturnNull();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);

    $connection->refresh();
    expect($connection->rate_limited_until)->toBeNull();
});

test('does not report MaxAttemptsExceededException raised for SyncBankingConnectionJob', function () {
    $queueJob = Mockery::mock(Job::class);
    $queueJob->shouldReceive('resolveName')->andReturn(SyncBankingConnectionJob::class);

    $exception = MaxAttemptsExceededException::forJob($queueJob);

    expect(app(ExceptionHandler::class)->shouldReport($exception))->toBeFalse();
});

test('still reports MaxAttemptsExceededException raised for other jobs', function () {
    $queueJob = Mockery::mock(Job::class);
    $queueJob->shouldReceive('resolveName')->andReturn(SendDailyBankTransactionsSyncedEmailJob::class);

    $exception = MaxAttemptsExceededException::forJob($queueJob);

    expect(app(ExceptionHandler::class)->shouldReport($exception))->toBeTrue();
});

test('a first sync that could not read balances is still owed its history', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        // The first sync already happened: it kept its transactions and set this,
        // and its balance call was the one the provider refused.
        'last_synced_at' => now()->subDay(),
    ]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-123',
    ]);

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->once()->andReturn(0);

    // Not a first sync any more, so the historical balances would have been lost
    // for good: the account has never had a balance to walk back from.
    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->once();
    $balanceSync->shouldReceive('calculateHistoricalBalances')->once();

    $job = new SyncBankingConnectionJob($connection);
    runSync($job, $transactionSync, $balanceSync);
});

/**
 * An account still holding a uid from the session a reconnect replaced: the
 * bank answers it with the same CLOSED_SESSION a closed session gets.
 *
 * @param  array<string, mixed>  $session
 */
function syncWithOneStaleAccount(array $session): array
{
    Mail::fake();

    $connection = enableBankingConnectionWithAccounts(2);
    [$current, $stale] = $connection->accounts->all();

    $balanceSync = Mockery::mock(BalanceSyncService::class);
    $balanceSync->shouldReceive('sync')->andReturnUsing(function (Account $account) use ($stale): void {
        if ($account->external_account_id === $stale->external_account_id) {
            throw new ExpiredBankingSessionException('Reconnect required.');
        }
    });
    $balanceSync->shouldReceive('calculateHistoricalBalances')->andReturnNull();

    $transactionSync = Mockery::mock(TransactionSyncService::class);
    $transactionSync->shouldReceive('sync')->andReturn(0);

    $provider = Mockery::mock(BankingProviderInterface::class);
    $provider->shouldReceive('getSession')->with($connection->session_id)->andReturn($session);
    app()->instance(BankingProviderInterface::class, $provider);

    runSync(new SyncBankingConnectionJob($connection), $transactionSync, $balanceSync);

    return [$connection->refresh(), $current->refresh(), $stale->refresh()];
}

test('an account the current session does not cover is unlinked instead of expiring the connection', function () {
    [$connection, $current, $stale] = syncWithOneStaleAccount([
        'status' => 'AUTHORIZED',
        'accounts' => ['ext-1'],
    ]);

    expect($connection->status)->toBe(BankingConnectionStatus::Active)
        ->and($connection->last_synced_at->isToday())->toBeTrue()
        ->and($current->external_account_id)->toBe('ext-1')
        ->and($stale->external_account_id)->toBeNull();

    Mail::assertNothingSent();
});

test('a closed session still expires the connection', function (array $session) {
    [$connection, , $stale] = syncWithOneStaleAccount($session);

    expect($connection->status)->toBe(BankingConnectionStatus::Expired)
        ->and($stale->external_account_id)->toBe('ext-2');
})->with([
    'the session is no longer authorized' => [['status' => 'CLOSED', 'accounts' => ['ext-1']]],
    'the session still lists the refused account' => [['status' => 'AUTHORIZED', 'accounts' => ['ext-1', 'ext-2']]],
    'the session response breaks its shape' => [['status' => 'AUTHORIZED']],
]);

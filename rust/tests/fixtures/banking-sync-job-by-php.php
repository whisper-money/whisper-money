<?php

/*
 * What PHP's `SyncBankingConnectionJob` makes of random Enable Banking connections, for
 * `banking_sync_job_parity.rs`: a user (maybe deleted, maybe with a suppressed address or the daily
 * digest switched off) with a connection in any status, its consent valid, about to lapse or lapsed,
 * maybe backed off, maybe out of retries, at a bank with or without a page budget, and one to three
 * accounts (maybe unkeyed, linked or mid-backfill) holding bank movements and balances. Each step is
 * one run of the job (attempt 1 or 2, full or not, any trigger) with Enable Banking answering from
 * canned replies, or the job dying outside `handle` (`failed()` alone). A run whose attempt ended
 * the job (its last, or one that failed itself) is followed by `failed()`, as the worker does.
 *
 * Recorded per step: how the run ended (the class it threw, whether it failed itself), what it sent
 * to the provider (method and URL, so the window asked for), and afterwards the connection's state,
 * every sync log row, the accounts' keys, markers, movement counts and balances, the mails queued
 * and the daily digests pushed.
 *
 * No provider is reached: every outbound request is answered by the fake, and one past the replies
 * gets a 404. The bank answers with pages of transactions, balances, sessions, errors (an expired or
 * closed session, 401/403 refusals, 429s with or without Retry-After or a spent daily allowance,
 * connector failures, 5xx), by timing out, or with payloads it shouldn't send.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-job-by-php.php \
 *         > rust/tests/fixtures/banking-sync-job-by-php.json
 */

use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingSyncLogStatus;
use App\Enums\BankingSyncTrigger;
use App\Enums\TransactionSource;
use App\Events\TransactionCreated;
use App\Jobs\SendDailyBankTransactionsSyncedEmailJob;
use App\Jobs\SyncBankingConnectionJob;
use App\Mail\BankingConnectionActionRequiredEmail;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\BankingSyncLog;
use App\Models\SuppressedEmailAddress;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Banking\Sync\BankingConnectionSyncerFactory;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Queue\TimeoutExceededException;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Event;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261219);
Carbon::setTestNow('2026-12-01 10:20:00');
Event::fake([TransactionCreated::class]);
Mail::fake();
Queue::fake();

$key = openssl_pkey_new(['private_key_bits' => 2048, 'private_key_type' => OPENSSL_KEYTYPE_RSA]);
openssl_pkey_export($key, $pem);
$keyPath = 'storage/framework/enable-banking-'.getmypid().'.pem';
file_put_contents(base_path($keyPath), $pem);
config([
    'services.enablebanking.enabled' => true,
    'services.enablebanking.app_id' => 'test-app-id',
    'services.enablebanking.private_key_path' => $keyPath,
    'services.enablebanking.redirect_url' => 'https://example.com/callback',
]);

/** The provider's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to the provider. */
$sent = [];
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent) {
    $sent[] = ['method' => $request->method(), 'url' => $request->url()];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status'], $answer['headers'] ?? []),
    };
});

$day = fn (int $offset): string => Carbon::parse('2026-12-01')->addDays($offset)->toDateString();

/** One transaction as a bank sends it. */
$transaction = fn (int $number): array => array_filter([
    'transaction_id' => mt_rand(1, 100) <= 70 ? "tx-{$number}" : null,
    'status' => $pick(['BOOK', 'BOOK', 'BOOK', 'PDNG']),
    'booking_date' => $day(mt_rand(-120, 0)),
    'transaction_amount' => ['amount' => sprintf('%d.%02d', mt_rand(0, 900), mt_rand(0, 99)), 'currency' => 'EUR'],
    'credit_debit_indicator' => $pick(['DBIT', 'DBIT', 'CRDT']),
    'remittance_information' => [$pick(['Grocery Store', 'Payroll ACME', 'Netflix', 'Rent'])],
    'balance_after_transaction' => $maybe(40) ? ['amount' => sprintf('%d.%02d', mt_rand(0, 9000), mt_rand(0, 99)), 'currency' => 'EUR'] : null,
], fn (mixed $value): bool => $value !== null);

/** One reply of the provider, whichever request it lands on. */
$answer = function (array $pool, array $uids) use ($pick, $maybe, $day): array {
    $roll = mt_rand(1, 100);
    if ($roll <= 50) {
        $page = array_map(fn (): array => $pick($pool), range(1, $pick([0, 1, 2, 3])));

        return ['kind' => 'status', 'status' => 200, 'json' => [
            'transactions' => $page,
            'continuation_key' => $maybe(35) ? 'next-'.mt_rand(1, 9) : null,
        ]];
    }
    if ($roll <= 75) {
        return ['kind' => 'status', 'status' => 200, 'json' => ['balances' => [[
            'balance_type' => $pick(['CLBD', 'ITAV', 'XPCD']),
            'balance_amount' => ['amount' => sprintf('%d.%02d', mt_rand(0, 90000), mt_rand(0, 99)), 'currency' => 'EUR'],
            'reference_date' => $maybe(70) ? $day(mt_rand(-3, 0)) : null,
        ]]]];
    }
    if ($roll <= 80) {
        return ['kind' => 'status', 'status' => 200, 'json' => $pick([
            ['status' => 'AUTHORIZED', 'accounts' => array_map(fn (string $uid): array => ['uid' => $uid], $uids)],
            ['status' => 'AUTHORIZED', 'accounts' => ['ext-other']],
            ['status' => 'AUTHORIZED', 'accounts' => []],
            ['status' => 'EXPIRED', 'accounts' => [['uid' => 'ext-other']]],
            ['accounts' => [['uid' => 'ext-other']]],
        ])];
    }
    if ($roll <= 84) {
        return $pick([
            ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
            ['kind' => 'status', 'status' => 200, 'json' => []],
            ['kind' => 'status', 'status' => 200, 'json' => ['transactions' => 'none']],
        ]);
    }

    return $pick([
        ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'EXPIRED_SESSION']],
        ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'CLOSED_SESSION']],
        ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'UNAUTHORIZED', 'message' => 'Invalid token']],
        ['kind' => 'status', 'status' => 403, 'json' => ['message' => 'Forbidden']],
        ['kind' => 'status', 'status' => 403, 'json' => ['detail' => ['error_name' => 'PsuActionRequiredException']]],
        ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
        ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests'], 'headers' => ['Retry-After' => '120', 'X-RateLimit-Remaining' => '0']],
        ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests'], 'headers' => ['Retry-After' => '0']],
        ['kind' => 'status', 'status' => 429, 'json' => ['message' => '[HUB046] Allowed number of accesses exceeded for consent.']],
        ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Maximum daily access exceeded'], 'headers' => ['Retry-After' => 'soon']],
        ['kind' => 'status', 'status' => 400, 'json' => ['code' => 400, 'message' => 'Error interacting with ASPSP', 'error' => 'ASPSP_ERROR']],
        ['kind' => 'status', 'status' => 400, 'json' => ['detail' => ['error_name' => 'AccountNotAccessibleException']]],
        ['kind' => 'status', 'status' => 422, 'json' => ['message' => 'Wrong transactions period requested']],
        ['kind' => 'status', 'status' => 500, 'json' => ['message' => 'Internal error']],
        ['kind' => 'status', 'status' => 503, 'json' => []],
        ['kind' => 'status', 'status' => 418, 'json' => ['message' => str_repeat('teapot ', 120)]],
        ['kind' => 'timeout'],
        ['kind' => 'timeout'],
    ]);
};

/**
 * A run aimed at the consent's health, account by account: balances refused by the bank's connector
 * with nothing to import (a silent run), our credentials refused with the session read after, or the
 * bank's connector failing the transactions too.
 */
$healthRun = function (int $accounts, bool $rejected) use ($pick): array {
    $reply = fn (int $status, array $json): array => ['kind' => 'status', 'status' => $status, 'json' => $json];
    $connectorFailure = $reply(400, ['code' => 400, 'message' => 'Error interacting with ASPSP', 'error' => 'ASPSP_ERROR']);
    $empty = $reply(200, ['transactions' => []]);
    $refusal = $pick([$reply(401, ['error' => 'UNAUTHORIZED']), $reply(403, ['message' => 'Forbidden'])]);
    $session = $pick([
        $reply(200, ['status' => 'AUTHORIZED', 'accounts' => []]),
        $reply(200, ['status' => 'EXPIRED', 'accounts' => []]),
        $reply(200, ['status' => 'REVOKED']),
        $reply(200, ['status' => null]),
        $reply(200, ['accounts' => []]),
        $reply(401, ['message' => 'Unauthorized']),
        $reply(404, []),
    ]);
    $perAccount = $rejected ? [$connectorFailure, $connectorFailure, $connectorFailure] : $pick([
        [$connectorFailure, $empty],
        [$connectorFailure, $empty],
        [$connectorFailure, $empty],
        [$refusal, $session, $empty],
        [$connectorFailure, $refusal, $session],
        [$connectorFailure, $connectorFailure, $connectorFailure],
    ]);

    return array_merge(...array_fill(0, $accounts, $perAccount));
};

/** The class a run threw, as the sync logs name it. */
$classOf = fn (?Throwable $error): ?string => $error === null ? null : get_class($error);

$syncLogs = fn (BankingConnection $connection): array => DB::table('banking_sync_logs')->where('banking_connection_id', $connection->id)->orderBy('id')->get()
    ->map(fn (object $row): array => [
        'status' => $row->status,
        'attempt' => (int) $row->attempt,
        'error_message' => $row->error_message,
        'error_class' => $row->error_class,
        'timed' => $row->duration_ms !== null,
        'metadata' => json_decode($row->metadata ?? 'null', true),
        'created_at' => $row->created_at,
    ])->all();

/** The rows the job reads and writes. */
$effects = function (BankingConnection $connection, User $user) use ($syncLogs): array {
    $row = DB::table('banking_connections')->where('id', $connection->id)->first();
    $accounts = DB::table('accounts')->where('banking_connection_id', $connection->id)->orderBy('id')->get()
        ->map(fn (object $account): array => [
            'id' => $account->id,
            'external_account_id' => $account->external_account_id,
            'transactions_paginate_before' => $account->transactions_paginate_before,
            'transactions' => DB::table('transactions')->where('account_id', $account->id)->count(),
            'balances' => DB::table('account_balances')->where('account_id', $account->id)->orderBy('balance_date')->get()
                ->map(fn (object $balance): array => [$balance->balance_date, (int) $balance->balance, (bool) $balance->derived])->all(),
        ])->all();

    return [
        'connection' => [
            'status' => $row->status,
            'error_message' => $row->error_message,
            'rate_limited_until' => $row->rate_limited_until,
            'consecutive_sync_failures' => (int) $row->consecutive_sync_failures,
            'broken_at' => $row->broken_at,
            'action_required_reason' => $row->action_required_reason,
            'last_synced_at' => $row->last_synced_at,
            'bank_transactions_email_cutoff_at' => $row->bank_transactions_email_cutoff_at,
        ],
        'sync_logs' => $syncLogs($connection),
        'accounts' => $accounts,
        'mails' => Mail::queued(BankingConnectionActionRequiredEmail::class, fn ($mail): bool => $mail->bankingConnection->id === $connection->id)
            ->map(fn ($mail): array => [class_basename($mail), $mail->to[0]['address'] ?? null, $mail->bankingConnection->status->value, $mail->reason->value])
            ->values()->all(),
        'digests' => Queue::pushed(SendDailyBankTransactionsSyncedEmailJob::class, fn ($job): bool => $job->user->id === $user->id)
            ->map(fn ($job): string => $job->reportDate)->values()->all(),
    ];
};

$banks = [['Trade Republic', 'DE'], ['BBVA', 'ES'], ['N26', 'ES'], ['ING', 'ES']];
$statuses = BankingConnectionStatus::cases();
$scenarios = [];

for ($number = 1; $number <= 400; $number++) {
    DB::beginTransaction();
    DB::table('banks')->delete();
    $user = User::factory()->onboarded()->create(['email' => "sync{$number}@example.com"]);
    $user->setting()->updateOrCreate([], ['notify_on_bank_transactions_synced' => $maybe(85)]);
    if ($maybe(8)) {
        SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => 'bounce', 'suppressed_at' => now()]);
    }
    $spaceId = $user->activeSpace()->id;
    [$bankName, $country] = $pick($banks);
    $bank = $maybe(85) ? Bank::factory()->create(['name' => $bankName, 'user_id' => $user->id]) : null;
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'space_id' => $spaceId,
        'aspsp_name' => $bankName,
        'aspsp_country' => $country,
        'status' => $pick([...$statuses, ...array_fill(0, 6, BankingConnectionStatus::Active), BankingConnectionStatus::Error, BankingConnectionStatus::Error]),
        'session_id' => $maybe(85) ? "session-{$number}" : null,
        'valid_until' => $pick([now()->addDays(60), now()->addDays(60), now()->addDays(60), now()->addDays(3), now()->addDays(3), now()->subDay(), null, null]),
        'last_synced_at' => $pick([null, now()->subHours(6), now()->subDays(2)]),
        'rate_limited_until' => $pick([null, null, null, null, null, null, now()->subHour(), now()->addHours(2)]),
        'consecutive_sync_failures' => $pick([0, 0, 0, 1, 2, 3]),
        'error_message' => $maybe(20) ? 'Old error' : null,
        'broken_at' => $pick([null, null, now()->subHours(3), now()->subDay(), now()->subDays(4)]),
        'action_required_reason' => $maybe(20) ? $pick(BankingConnectionActionReason::cases()) : null,
        'bank_transactions_email_cutoff_at' => $maybe(20) ? now()->subDays(3) : null,
        // One in ten starts as a connection its bank may have been rejecting for over a day.
        ...($number % 10 === 0 ? [
            'status' => BankingConnectionStatus::Error,
            'valid_until' => now()->addDays(60),
            'rate_limited_until' => null,
            'consecutive_sync_failures' => $pick([0, 1, 2]),
            'broken_at' => $pick([now()->subHours(3), now()->subDay(), now()->subDays(4)]),
            'action_required_reason' => null,
        ] : []),
    ]);

    $pool = array_map(fn (int $index): array => $transaction($number * 100 + $index), range(1, mt_rand(3, 8)));
    $accountIds = [];
    $transactionIds = [];
    $balanceIds = [];
    $uids = [];
    foreach (range(1, $pick([1, 2, 2, 3])) as $index) {
        $uid = $maybe(92) ? "ext-{$number}-{$index}" : null;
        $uids[] = $uid ?? 'none';
        $account = Account::factory()->create([
            'user_id' => $user->id,
            'space_id' => $spaceId,
            'bank_id' => $bank?->id,
            'banking_connection_id' => $connection->id,
            'external_account_id' => $uid,
            'currency_code' => 'EUR',
            'linked_at' => $maybe(10) ? now()->subMonth() : null,
            'transactions_paginate_before' => $maybe(15) ? $day(mt_rand(-200, -10)) : null,
        ]);
        $accountIds[] = $account->id;
        foreach (range(1, $pick([0, 0, 1, 3])) as $count) {
            $transactionIds[] = Transaction::factory()->create([
                'user_id' => $user->id,
                'space_id' => $spaceId,
                'account_id' => $account->id,
                'category_id' => null,
                'source' => $pick([TransactionSource::EnableBanking, TransactionSource::EnableBanking, TransactionSource::ManuallyCreated]),
                'transaction_date' => $day($pick([-200, -40, -5, -1, 4])),
                'source_date' => $maybe(10) ? $day(-20) : null,
                'deleted_at' => $maybe(10) ? now()->subDay() : null,
            ])->id;
        }
        if ($maybe(40)) {
            $balanceIds[] = AccountBalance::factory()->create([
                'account_id' => $account->id,
                'balance_date' => $day(mt_rand(-30, 0)),
                'balance' => mt_rand(0, 900000),
                'derived' => $maybe(40),
            ])->id;
        }
    }
    // Earlier runs, six hours apart: mostly the streak of silent ones that expires a consent, some
    // with a run in it that breaks the streak.
    if ($maybe(45)) {
        $broken = $maybe(35) ? mt_rand(1, 7) : null;
        foreach (range($pick([7, 7, 7, 6, 9]), 1) as $ago) {
            $breaks = $ago === $broken;
            $change = $breaks ? $pick(['failed', 'manual', 'reconnect', 'expired', 'served', 'unknown', 'skipped', 'old']) : null;
            BankingSyncLog::query()->create([
                'banking_connection_id' => $connection->id,
                'status' => match ($change) {
                    'failed' => BankingSyncLogStatus::Failed,
                    'expired', 'skipped' => BankingSyncLogStatus::Skipped,
                    default => BankingSyncLogStatus::Success,
                },
                'attempt' => 1,
                'duration_ms' => 900,
                'metadata' => [
                    'trigger' => in_array($change, ['manual', 'reconnect'], true) ? $change : 'scheduled',
                    ...match ($change) {
                        'expired' => ['reason' => 'expired'],
                        'skipped' => ['reason' => 'rate_limited'],
                        'unknown' => [],
                        default => ['served_nothing' => $change !== 'served'],
                    },
                ],
                'created_at' => $change === 'old' ? now()->subDays(4) : now()->subHours(6 * $ago),
            ]);
        }
    }
    if ($maybe(5)) {
        $user->delete();
    }

    $sql = array_values(array_filter([
        $insert('users', 'id', [$user->id]),
        $insert('user_settings', 'user_id', [$user->id]),
        $insert('suppressed_email_addresses', 'email', [$user->email]),
        $insert('spaces', 'id', [$spaceId]),
        $insert('space_user', 'user_id', [$user->id]),
        $insert('banks', 'id', array_values(array_filter([$bank?->id]))),
        $insert('banking_connections', 'id', [$connection->id]),
        $insert('accounts', 'id', $accountIds),
        $insert('transactions', 'id', $transactionIds),
        $insert('account_balances', 'id', $balanceIds),
    ]));
    // Without their ids: the replay's own runs take ids from the same sequence.
    foreach (DB::table('banking_sync_logs')->where('banking_connection_id', $connection->id)->orderBy('id')->get() as $log) {
        $sql[] = 'INSERT INTO `banking_sync_logs` (`banking_connection_id`, `status`, `attempt`, `duration_ms`, `metadata`, `created_at`) VALUES ('
            .implode(', ', array_map(fn (mixed $value): string => DB::getPdo()->quote((string) $value), [$log->banking_connection_id, $log->status, $log->attempt, $log->duration_ms, $log->metadata, $log->created_at])).')';
    }

    $steps = [];
    foreach (range(1, mt_rand(1, 4)) as $count) {
        $sent = [];
        $run = [
            'kind' => $maybe(10) ? 'death' : 'handle',
            'attempt' => $pick([1, 1, 2]),
            'full_sync' => $maybe(15),
            'trigger' => $pick([BankingSyncTrigger::Scheduled, BankingSyncTrigger::Manual, BankingSyncTrigger::Command])->value,
        ];
        $rejected = $number % 10 === 0 && $count === 1;
        if ($rejected) {
            $run = [...$run, 'kind' => 'handle', 'attempt' => 2, 'full_sync' => false];
        }
        $answers = $planned = $rejected || $maybe(40)
            ? $healthRun(count(array_filter($uids, fn (string $uid): bool => $uid !== 'none')) ?: 1, $rejected)
            : array_map(fn (): array => $answer($pool, $uids), range(1, $pick([1, 2, 3, 5, 8])));
        $job = (new SyncBankingConnectionJob(BankingConnection::withTrashed()->find($connection->id), $run['full_sync'], BankingSyncTrigger::from($run['trigger'])))
            ->withFakeQueueInteractions();
        $job->job->attempts = $run['attempt'];
        $thrown = null;

        if ($run['kind'] === 'death') {
            $job->failed(new TimeoutExceededException('App\Jobs\SyncBankingConnectionJob has timed out.'));
        } else {
            try {
                $job->handle(app(BankingConnectionSyncerFactory::class));
            } catch (Throwable $error) {
                $thrown = $error;
            }
            // The worker calls `failed()` once the job fails for good: it failed itself, or its last
            // attempt threw.
            if ($job->job->hasFailed()) {
                $job->failed($job->job->failedWith);
            } elseif ($thrown !== null && $run['attempt'] >= $job->tries) {
                $job->failed($thrown);
            }
        }

        $steps[] = [
            'run' => $run,
            'answers' => $planned,
            'outcome' => ['threw' => $classOf($thrown), 'failed_itself' => $job->job->hasFailed()],
            'sent' => $sent,
            'effects' => $effects($connection, $user),
        ];
    }

    $scenarios[] = ['connection' => $connection->id, 'user' => $user->id, 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

unlink(base_path($keyPath));
echo json_encode(['scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

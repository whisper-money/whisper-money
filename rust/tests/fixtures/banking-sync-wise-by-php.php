<?php

/*
 * What PHP's `SyncBankingConnectionJob` makes of random Wise connections, for
 * `banking_sync_job_parity.rs`: a user (maybe deleted, maybe with a suppressed address) with a Wise
 * connection in any status, maybe backed off or out of retries, and one to three currency wallets
 * keyed `"{profileId}:{currency}"` (maybe unkeyed, without a colon, or with a profile that isn't a
 * number) holding earlier Wise transactions (some deleted) and balances. Each step is one run of the
 * job (attempt 1 or 2, full or not, any trigger) with Wise answering from canned replies, or the
 * job dying outside `handle`. A run that ended the job is followed by `failed()`, as the worker does.
 *
 * Recorded per step: how the run ended, what it sent to Wise (method, URL and token), and
 * afterwards the connection, its sync logs, the wallets' balances and every transaction of them
 * (amount, description, day, ids, raw data), the mails queued.
 *
 * Wise answers with borderless accounts and pages of activities (transfers, card payments and
 * checks, conversions, cashback reversals, amounts in the wallet's currency, another one or none,
 * with or without `<positive>`, thousands separators, signs and tags), with errors (401, 403,
 * 404, 429 with or without Retry-After, 5xx), by timing out, or with payloads it shouldn't send (not
 * JSON, a scalar, activities that aren't a list, a cursor that is one, an activity that is text).
 *
 * A type error's message names the PHP file and line it was called from: that tail is dropped.
 * No provider is reached: every outbound request is answered by the fake, one past the replies
 * with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-wise-by-php.php \
 *         > rust/tests/fixtures/banking-sync-wise-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\BankingSyncTrigger;
use App\Enums\TransactionSource;
use App\Events\TransactionCreated;
use App\Jobs\SyncBankingConnectionJob;
use App\Mail\BankingConnectionAuthFailedEmail;
use App\Mail\BankingConnectionExpiredEmail;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\BankingConnection;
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

mt_srand(20261221);
Carbon::setTestNow('2026-12-01 10:20:00');
Event::fake([TransactionCreated::class]);
Mail::fake();
Queue::fake();

/** The provider's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to the provider. */
$sent = [];
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent) {
    $sent[] = ['method' => $request->method(), 'url' => $request->url(), 'authorization' => $request->header('Authorization')[0] ?? null];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status'], $answer['headers'] ?? []),
    };
});

$activityIds = array_map(fn (int $n): string => "TRANSFER-{$n}", range(1, 12));

/** One activity as Wise lists it. */
$activity = fn () => $maybe(2) ? 'not an activity' : array_filter([
    'id' => $pick([...$activityIds, ...$activityIds, mt_rand(100, 104), null]),
    'type' => $pick(['TRANSFER', 'TRANSFER', 'CARD_PAYMENT', 'CARD_PAYMENT', 'CARD_CHECK', 'CONVERSION', 'CARD_CASHBACK_REVERSAL', 'BALANCE_DEPOSIT', null]),
    'title' => $pick(['<strong>Ana García</strong>', 'Paid to <strong>Café Sol</strong>', 'Conversion EUR → USD', 'a < b', '', null, '  Rent  ']),
    'primaryAmount' => $pick([
        '<positive>+ 500 EUR</positive>', '1,234.56 EUR', '12.5 USD', '- 3 GBP', '0 EUR', '<negative>- 1,000 JPY</negative>',
        '<positive>+ 1,500.75 USD</positive>', '7 EUR', 'abc', '', '500EUR', '1.2.3 EUR', '. EUR', 'eur 5', null,
    ]),
    'secondaryAmount' => $pick([null, null, '10 EUR', '<positive>9.99 EUR</positive>', '', '3,000 JPY', '1 usd']),
    'createdOn' => $maybe(95) ? $pick(['2026-11-03T10:00:00.000Z', '2026-11-30T23:59:59Z', '2025-12-25T08:00:00Z', '2026-12-01T00:00:01Z']) : null,
], fn (mixed $value): bool => $value !== null);

/** One reply of Wise, whichever request it lands on. */
$answer = function () use ($pick, $maybe, $activity): array {
    $roll = mt_rand(1, 100);
    if ($roll <= 30) {
        $balances = array_map(fn (): array => array_filter([
            'currency' => $maybe(92) ? $pick(['EUR', 'USD', 'GBP', 'JPY']) : null,
            'amount' => $maybe(90) ? ['value' => $pick([123.45, 0, -12.3, 1000, '45.10', '1,234.5', null]), 'currency' => 'EUR'] : null,
        ], fn (mixed $value): bool => $value !== null), range(1, mt_rand(0, 3)));

        return ['kind' => 'status', 'status' => 200, 'json' => $pick([
            [['id' => 1, 'profileId' => 101, 'balances' => $balances]],
            [['id' => 1, 'profileId' => 101, 'balances' => $balances]],
            [['id' => 1, 'balances' => ['main' => $balances[0] ?? ['currency' => 'EUR', 'amount' => ['value' => 5]]]]],
            [],
            [['id' => 2]],
        ])];
    }
    if ($roll <= 70) {
        $page = ['activities' => array_map(fn () => $activity(), range(1, $pick([0, 1, 2, 3, 4])))];
        if ($maybe(35)) {
            $page['cursor'] = $pick(['c-1', 'c-2', 'next page', 7]);
        }

        return ['kind' => 'status', 'status' => 200, 'json' => $page];
    }
    if ($roll <= 78) {
        return $pick([
            ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
            ['kind' => 'raw', 'status' => 200, 'body' => ''],
            ['kind' => 'raw', 'status' => 200, 'body' => '5'],
            ['kind' => 'raw', 'status' => 200, 'body' => '"text"'],
            ['kind' => 'status', 'status' => 200, 'json' => ['activities' => 'none']],
            ['kind' => 'status', 'status' => 200, 'json' => ['activities' => [], 'cursor' => ['x']]],
            ['kind' => 'status', 'status' => 200, 'json' => [5]],
            ['kind' => 'status', 'status' => 200, 'json' => [['id' => 1, 'balances' => 'none']]],
        ]);
    }

    return $pick([
        ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'invalid_token']],
        ['kind' => 'status', 'status' => 403, 'json' => ['message' => 'Forbidden']],
        ['kind' => 'status', 'status' => 404, 'json' => ['error' => 'not_found']],
        ['kind' => 'status', 'status' => 400, 'json' => ['errors' => [['code' => 'bad']]]],
        ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
        ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests'], 'headers' => ['Retry-After' => '120']],
        ['kind' => 'status', 'status' => 500, 'json' => ['message' => 'Internal error']],
        ['kind' => 'status', 'status' => 503, 'json' => []],
        ['kind' => 'timeout'],
        ['kind' => 'timeout'],
    ]);
};

/** The class a run threw, as the sync logs name it. */
$classOf = fn (?Throwable $error): ?string => $error === null ? null : get_class($error);
/** A type error's message without the PHP file and line it was called from. */
$message = fn (?string $message): ?string => $message === null ? null : preg_replace('/, called in .* on line \d+$/s', '', $message);

$syncLogs = fn (BankingConnection $connection): array => DB::table('banking_sync_logs')->where('banking_connection_id', $connection->id)->orderBy('id')->get()
    ->map(fn (object $row): array => [
        'status' => $row->status,
        'attempt' => (int) $row->attempt,
        'error_message' => $message($row->error_message),
        'error_class' => $row->error_class,
        'timed' => $row->duration_ms !== null,
        'metadata' => (function (?array $metadata) use ($message): ?array {
            if (isset($metadata['error'])) {
                $metadata['error'] = $message($metadata['error']);
            }

            return $metadata;
        })(json_decode($row->metadata ?? 'null', true)),
        'created_at' => $row->created_at,
    ])->all();

/** The rows the job reads and writes. */
$effects = function (BankingConnection $connection, User $user) use ($syncLogs): array {
    $row = DB::table('banking_connections')->where('id', $connection->id)->first();
    $accountIds = DB::table('accounts')->where('banking_connection_id', $connection->id)->orderBy('id')->pluck('id');
    $accounts = DB::table('accounts')->whereIn('id', $accountIds)->orderBy('id')->get()
        ->map(fn (object $account): array => [
            'id' => $account->id,
            'external_account_id' => $account->external_account_id,
            'transactions_paginate_before' => $account->transactions_paginate_before,
            'transactions' => DB::table('transactions')->where('account_id', $account->id)->count(),
            'balances' => DB::table('account_balances')->where('account_id', $account->id)->orderBy('balance_date')->get()
                ->map(fn (object $balance): array => [$balance->balance_date, (int) $balance->balance, (bool) $balance->derived])->all(),
        ])->all();
    $transactions = DB::table('transactions')->whereIn('account_id', $accountIds)->get()
        ->map(fn (object $transaction): array => [
            'account_id' => $transaction->account_id,
            'description' => $transaction->description,
            'original_description' => $transaction->original_description,
            'transaction_date' => $transaction->transaction_date,
            'amount' => (int) $transaction->amount,
            'currency_code' => $transaction->currency_code,
            'source' => $transaction->source,
            'external_transaction_id' => $transaction->external_transaction_id,
            'dedup_fingerprint' => $transaction->dedup_fingerprint,
            'raw_data' => json_decode($transaction->raw_data ?? 'null', true),
            'deleted' => $transaction->deleted_at !== null,
        ])
        ->sortBy(fn (array $transaction): string => json_encode([$transaction['dedup_fingerprint'], $transaction['account_id'], $transaction['external_transaction_id'], $transaction['description'], $transaction['amount']]))
        ->values()->all();

    return [
        'connection' => [
            'status' => $row->status,
            'error_message' => $row->error_message,
            'rate_limited_until' => $row->rate_limited_until,
            'consecutive_sync_failures' => (int) $row->consecutive_sync_failures,
            'last_synced_at' => $row->last_synced_at,
            'bank_transactions_email_cutoff_at' => $row->bank_transactions_email_cutoff_at,
        ],
        'sync_logs' => $syncLogs($connection),
        'accounts' => $accounts,
        'transactions' => $transactions,
        'mails' => collect([BankingConnectionExpiredEmail::class, BankingConnectionAuthFailedEmail::class])
            ->flatMap(fn (string $class) => Mail::queued($class, fn ($mail): bool => $mail->bankingConnection->id === $connection->id)
                ->map(fn ($mail): array => [class_basename($class), $mail->to[0]['address'] ?? null, $mail->bankingConnection->status->value]))
            ->values()->all(),
        'digests' => [],
    ];
};

$statuses = BankingConnectionStatus::cases();
$scenarios = [];

for ($number = 1; $number <= 300; $number++) {
    DB::beginTransaction();
    $user = User::factory()->onboarded()->create(['email' => "wise{$number}@example.com"]);
    if ($maybe(8)) {
        SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => 'bounce', 'suppressed_at' => now()]);
    }
    $spaceId = $user->activeSpace()->id;
    $connection = BankingConnection::factory()->wise()->create([
        'user_id' => $user->id,
        'space_id' => $spaceId,
        'api_token' => "test-wise-token-{$number}",
        'status' => $pick([...$statuses, ...array_fill(0, 6, BankingConnectionStatus::Active), BankingConnectionStatus::Error, BankingConnectionStatus::Error]),
        'last_synced_at' => $pick([null, now()->subHours(6), now()->subDays(2), now()->subMonths(3)]),
        'rate_limited_until' => $pick([null, null, null, null, null, null, now()->subHour(), now()->addHours(2)]),
        'consecutive_sync_failures' => $pick([0, 0, 0, 1, 2, 3]),
        'error_message' => $maybe(20) ? 'Old error' : null,
    ]);

    $accountIds = [];
    $transactionIds = [];
    $balanceIds = [];
    foreach (range(1, $pick([1, 2, 2, 3])) as $index) {
        $currency = $pick(['EUR', 'EUR', 'USD', 'GBP', 'JPY']);
        $key = match (true) {
            $maybe(5) => null,
            $maybe(3) => "101{$currency}",
            $maybe(3) => "abc:{$currency}",
            default => $pick(['101', '101', '202']).':'.$currency,
        };
        $account = Account::factory()->create([
            'user_id' => $user->id,
            'space_id' => $spaceId,
            'bank_id' => null,
            'banking_connection_id' => $connection->id,
            'name' => $pick(['Wise Personal EUR', 'Wise Business USD', "Wise {$currency} {$index}"]),
            'external_account_id' => $key,
            'currency_code' => $maybe(90) ? $currency : 'EUR',
        ]);
        $accountIds[] = $account->id;
        $seeded = [];
        foreach (range(1, $pick([0, 0, 1, 2])) as $count) {
            $externalId = $pick([...array_diff($activityIds, $seeded), null]);
            $seeded[] = $externalId;
            $transactionIds[] = Transaction::factory()->create([
                'user_id' => $user->id,
                'space_id' => $spaceId,
                'account_id' => $account->id,
                'category_id' => null,
                'source' => TransactionSource::Wise,
                'external_transaction_id' => $externalId,
                'dedup_fingerprint' => $externalId !== null && $maybe(60) ? 'fp_'.hash('sha256', "wise_activity_id\x1f{$externalId}") : null,
                'transaction_date' => '2026-11-0'.mt_rand(1, 9),
                'deleted_at' => $maybe(15) ? now()->subDay() : null,
            ])->id;
        }
        if ($maybe(40)) {
            $balanceIds[] = AccountBalance::factory()->create([
                'account_id' => $account->id,
                'balance_date' => $maybe(50) ? '2026-12-01' : '2026-11-2'.mt_rand(0, 9),
                'balance' => mt_rand(0, 900000),
                'derived' => $maybe(40),
            ])->id;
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
        $insert('banking_connections', 'id', [$connection->id]),
        $insert('accounts', 'id', $accountIds),
        $insert('transactions', 'id', $transactionIds),
        $insert('account_balances', 'id', $balanceIds),
    ]));

    $steps = [];
    foreach (range(1, mt_rand(1, 4)) as $count) {
        $sent = [];
        $run = [
            'kind' => $maybe(8) ? 'death' : 'handle',
            'attempt' => $pick([1, 1, 2]),
            'full_sync' => $maybe(15),
            'trigger' => $pick([BankingSyncTrigger::Scheduled, BankingSyncTrigger::Manual, BankingSyncTrigger::Command])->value,
        ];
        $answers = $planned = array_map(fn (): array => $answer(), range(1, $pick([1, 2, 3, 5, 8])));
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

    // The rows carry the token encrypted with this run's APP_KEY: the replay encrypts it again with its own.
    $scenarios[] = ['connection' => $connection->id, 'user' => $user->id, 'api_token' => "test-wise-token-{$number}", 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode(['scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

<?php

/*
 * What PHP's `SyncBankingConnectionJob` and `SyncBinanceHistoricalBalancesJob` make of random
 * Binance connections, for `banking_sync_job_parity.rs`: a user (maybe deleted, maybe with a
 * suppressed address) with a Binance connection in any status, maybe backed off or out of retries,
 * and one or two portfolio accounts (maybe unkeyed, in EUR, USD, GBP, JPY, CHF or ARS) holding
 * earlier balances and invested amounts. Each step is one run of the sync job (attempt 1 or 2, full
 * or not, any trigger), the job dying outside `handle`, or one run of the historical job a first
 * sync queues, on one of the accounts (attempt 1 or 3, the last). A run that ended a job is
 * followed by `failed()`, as the worker does, and the worker's unique lock is freed when the
 * historical job ends.
 *
 * Recorded per step: how the run ended (for the historical job, the class and message it threw),
 * what it sent to Binance (method, URL with the wall clock's timestamp read as `T` and the
 * signature left out, key, and whether the signature signs the rest of the query with the secret),
 * and afterwards the connection, its sync logs, the accounts' balances with their invested
 * amounts, the mails queued and the historical jobs queued with their delay.
 *
 * Binance answers each endpoint from its own canned replies, in the order they are asked for: the
 * account (assets fiat, stable, crypto and unknown, amounts as text or numbers, some empty or
 * negative), the ticker (some pairs, a zero price, one missing its price), the daily snapshots
 * (days with a BTC valuation as text or a number, zero, missing or null, days without a time).
 * Any reply may instead be an HTTP error (400, 401, 403, 418, 429, 5xx), a timeout, or a payload it
 * shouldn't send (not JSON, empty, a scalar, an account without balances or with balances that
 * aren't a list, snapshots that aren't a list). A 429 is retried after the backoff, which
 * `Sleep::fake()` skips. The rates a conversion uses come from a fixed table, answered apart.
 *
 * No provider is reached: every outbound request is answered by the fake, one past an endpoint's
 * replies with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-binance-by-php.php \
 *         > rust/tests/fixtures/banking-sync-binance-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\BankingSyncTrigger;
use App\Jobs\SyncBankingConnectionJob;
use App\Jobs\SyncBinanceHistoricalBalancesJob;
use App\Mail\BankingConnectionAuthFailedEmail;
use App\Mail\BankingConnectionExpiredEmail;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\BankingConnection;
use App\Models\SuppressedEmailAddress;
use App\Models\User;
use App\Services\Banking\BinanceBalanceSyncService;
use App\Services\Banking\Sync\BankingConnectionSyncerFactory;
use Illuminate\Bus\UniqueLock;
use Illuminate\Contracts\Cache\Repository as CacheRepository;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Queue\TimeoutExceededException;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Sleep;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261218);
Carbon::setTestNow('2026-12-01 10:20:00');
config(['cache.default' => 'array']);
Mail::fake();
Queue::fake();
Sleep::fake();

/** The rates the currency API answers with, whichever day and base: some pairs are missing. */
const RATES = [
    'eur' => ['eur' => 1, 'usd' => 1.08, 'gbp' => 0.85, 'btc' => 0.0000125, 'eth' => 0.0004, 'sol' => 0.007],
    'usd' => ['usd' => 1, 'eur' => 0.925, 'jpy' => 151.3, 'btc' => 0.0000115, 'pepe' => 90000],
    'gbp' => ['gbp' => 1, 'eur' => 1.17, 'usd' => 1.27],
    'jpy' => ['jpy' => 1, 'usd' => 0.0066, 'btc' => 0.0000000761],
    'chf' => ['chf' => 1, 'usd' => 1.12],
];

/** Each endpoint's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to Binance. */
$sent = [];
/** The secret the connection signs with. */
$secret = '';
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent, &$secret) {
    if (str_contains($request->url(), 'currency-api')) {
        return Http::response(RATES);
    }
    $signed = preg_match('/\?(.*)&signature=([0-9a-f]*)$/', $request->url(), $query)
        ? hash_hmac('sha256', $query[1], $secret) === $query[2]
        : null;
    $sent[] = [
        'method' => $request->method(),
        'url' => preg_replace(['/timestamp=\d+/', '/&signature=[0-9a-f]*$/'], ['timestamp=T', ''], $request->url()),
        'x-mbx-apikey' => $request->header('X-MBX-APIKEY')[0] ?? null,
        'signed' => $signed,
    ];
    $endpoint = match (true) {
        str_contains($request->url(), '/api/v3/account') => 'account',
        str_contains($request->url(), '/api/v3/ticker/price') => 'ticker',
        str_contains($request->url(), '/sapi/v1/accountSnapshot') => 'snapshots',
        default => 'other',
    };
    $answer = array_shift($answers[$endpoint]) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status']),
    };
});

$ok = fn (mixed $json): array => ['kind' => 'status', 'status' => 200, 'json' => $json];

/** The account's holdings: fiat, stablecoins, crypto and assets nothing prices. */
$holdings = fn (): array => collect(['BTC', 'ETH', 'SOL', 'BNB', 'USDT', 'USDC', 'FDUSD', 'EUR', 'USD', 'GBP', 'JPY', 'PEPE', 'LDBTC'])
    ->filter(fn (): bool => $maybe(30))
    ->map(fn (string $asset): array => [
        'asset' => $asset,
        'free' => $pick(['0.5', '10', '0', '0.00000000', '-1', 'abc', '1234.5678', 3, 0.25]),
        'locked' => $pick(['0', '0', '0.0', '1.5', 2]),
    ])->values()->all();

/** Binance's ticker: some pairs, a zero price, sometimes a pair missing its price. */
$ticker = function () use ($pick, $maybe): array {
    $pairs = collect([
        'BTCEUR' => '80000.5', 'BTCUSDT' => '86000', 'ETHEUR' => '2500.25', 'ETHUSDT' => '2700', 'SOLUSDT' => '150',
        'BNBUSDT' => '600', 'EURUSDT' => $pick(['1.08', '1.08', '0']), 'GBPUSDT' => '1.27', 'BTCGBP' => '68000', 'BTCJPY' => '13000000',
        'BTCTRY' => '3000000', 'USDTJPY' => '151',
    ])->filter(fn (): bool => $maybe(60))->map(fn (string $price, string $symbol): array => ['symbol' => $symbol, 'price' => $price])->values()->all();
    if ($maybe(4)) {
        $pairs[] = ['symbol' => 'XRPUSDT'];
    }

    return $pairs;
};

/** One window's daily snapshots: valued in BTC as text or a number, zero, missing, null; some without a time. */
$snapshots = fn (): array => array_map(fn (): array => array_filter([
    'type' => 'spot',
    'updateTime' => $maybe(95) ? Carbon::parse('2026-06-01')->addDays(mt_rand(0, 182))->addMinutes(mt_rand(0, 1439))->getTimestampMs() : 'absent',
    'data' => $maybe(95) ? array_filter([
        'balances' => [],
        'totalAssetOfBtc' => $pick(['0.5', '1.25', '0', 0.02, 2, null, 'absent']),
    ], fn (mixed $value): bool => $value !== 'absent') : 'absent',
], fn (mixed $value): bool => $value !== 'absent'), range(1, $pick([0, 0, 1, 2, 3, 5])));

/** A reply that isn't what was asked for: an error, a timeout or a payload it shouldn't send. */
$failure = fn (string $endpoint): array => $pick([
    ['kind' => 'status', 'status' => 401, 'json' => ['code' => -2015, 'msg' => 'Invalid API-key, IP, or permissions for action.']],
    ['kind' => 'status', 'status' => 403, 'json' => []],
    ['kind' => 'status', 'status' => 400, 'json' => ['code' => -1102, 'msg' => 'Mandatory parameter was not sent.']],
    ['kind' => 'status', 'status' => 418, 'json' => ['code' => -1003, 'msg' => 'Way too many requests; IP banned.']],
    ['kind' => 'status', 'status' => 429, 'json' => ['code' => -1003, 'msg' => 'Too many requests.']],
    ['kind' => 'status', 'status' => 500, 'json' => ['code' => -1000]],
    ['kind' => 'status', 'status' => 503, 'json' => []],
    ['kind' => 'timeout'],
    ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
    ['kind' => 'raw', 'status' => 200, 'body' => ''],
    ['kind' => 'raw', 'status' => 200, 'body' => '5'],
    ['kind' => 'raw', 'status' => 200, 'body' => '"text"'],
    ...match ($endpoint) {
        'account' => [
            ['kind' => 'status', 'status' => 200, 'json' => ['canTrade' => true]],
            ['kind' => 'status', 'status' => 200, 'json' => ['balances' => null]],
            ['kind' => 'status', 'status' => 200, 'json' => ['balances' => 'none']],
        ],
        'snapshots' => [
            ['kind' => 'status', 'status' => 200, 'json' => ['code' => 200, 'msg' => '']],
            ['kind' => 'status', 'status' => 200, 'json' => ['snapshotVos' => null]],
            ['kind' => 'status', 'status' => 200, 'json' => ['snapshotVos' => 'none']],
        ],
        default => [['kind' => 'status', 'status' => 200, 'json' => ['symbol' => 'BTCEUR', 'price' => '1']]],
    },
]);

/** Each endpoint's replies to a run, some of them failures; a 429 comes on top of the reply it delays. */
$replies = function (int $accounts) use ($pick, $maybe, $ok, $holdings, $ticker, $snapshots, $failure): array {
    $replies = [
        'account' => array_map(fn () => $ok(['balances' => $maybe(10) ? [] : $holdings()]), range(1, $accounts)),
        'ticker' => array_map(fn () => $ok($ticker()), range(1, $accounts)),
        'snapshots' => array_map(fn () => $ok(['snapshotVos' => $snapshots()]), range(1, 7 * $accounts)),
    ];
    foreach (range(1, $pick([0, 0, 0, 1, 1, 2])) as $count) {
        if ($count === 0) {
            continue;
        }
        $endpoint = $pick(['account', 'ticker', 'snapshots', 'snapshots']);
        $failed = $failure($endpoint);
        $at = mt_rand(0, min(count($replies[$endpoint]) - 1, $endpoint === 'snapshots' ? 7 : 1));
        array_splice($replies[$endpoint], $at, ($failed['status'] ?? 0) === 429 ? 0 : 1, [$failed]);
    }
    if ($maybe(8)) {
        $endpoint = $pick(['account', 'snapshots']);
        $replies[$endpoint] = array_merge(array_fill(0, $pick([1, 3, 4]), ['kind' => 'status', 'status' => 429, 'json' => ['code' => -1003, 'msg' => 'Too many requests.']]), $replies[$endpoint]);
    }

    return $replies;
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

/** The rows the jobs read and write, and the historical jobs queued for the accounts. */
$effects = function (BankingConnection $connection, User $user, array $accountIds) use ($syncLogs): array {
    $row = DB::table('banking_connections')->where('id', $connection->id)->first();
    $accounts = DB::table('accounts')->whereIn('id', $accountIds)->orderBy('id')->get()
        ->map(fn (object $account): array => [
            'id' => $account->id,
            'external_account_id' => $account->external_account_id,
            'transactions_paginate_before' => $account->transactions_paginate_before,
            'transactions' => DB::table('transactions')->where('account_id', $account->id)->count(),
            'balances' => DB::table('account_balances')->where('account_id', $account->id)->orderBy('balance_date')->get()
                ->map(fn (object $balance): array => [$balance->balance_date, (int) $balance->balance, (bool) $balance->derived])->all(),
        ])->all();
    $invested = DB::table('account_balances')->whereIn('account_id', $accountIds)->orderBy('account_id')->orderBy('balance_date')->get()
        ->map(fn (object $balance): array => [$balance->account_id, $balance->balance_date, $balance->invested_amount === null ? null : (int) $balance->invested_amount])->all();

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
        'invested' => $invested,
        'mails' => collect([BankingConnectionExpiredEmail::class, BankingConnectionAuthFailedEmail::class])
            ->flatMap(fn (string $class) => Mail::queued($class, fn ($mail): bool => $mail->bankingConnection->id === $connection->id)
                ->map(fn ($mail): array => [class_basename($class), $mail->to[0]['address'] ?? null, $mail->bankingConnection->status->value]))
            ->values()->all(),
        'digests' => [],
        'historical_jobs' => Queue::pushed(SyncBinanceHistoricalBalancesJob::class, fn (SyncBinanceHistoricalBalancesJob $job): bool => in_array($job->account->id, $accountIds, true))
            ->map(fn (SyncBinanceHistoricalBalancesJob $job): array => [$job->account->id, (int) now()->diffInSeconds($job->delay)])
            ->values()->all(),
    ];
};

$statuses = BankingConnectionStatus::cases();
$scenarios = [];

for ($number = 1; $number <= 300; $number++) {
    DB::beginTransaction();
    Cache::flush();
    $user = User::factory()->onboarded()->create(['email' => "binance{$number}@example.com", 'currency_code' => $pick(['EUR', 'EUR', 'USD'])]);
    if ($maybe(8)) {
        SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => 'bounce', 'suppressed_at' => now()]);
    }
    $spaceId = $user->activeSpace()->id;
    $secret = $pick(["test-binance-secret-{$number}", "test-binance-secret-{$number}", 'secret with ü+&= signs', '']);
    $connection = BankingConnection::factory()->binance()->create([
        'user_id' => $user->id,
        'space_id' => $spaceId,
        'api_token' => "test-binance-key-{$number}",
        'api_secret' => $secret,
        'status' => $pick([...$statuses, ...array_fill(0, 6, BankingConnectionStatus::Active), BankingConnectionStatus::Error, BankingConnectionStatus::Error]),
        'last_synced_at' => $pick([null, null, now()->subHours(6), now()->subDays(2), now()->subMonths(3)]),
        'rate_limited_until' => $pick([null, null, null, null, null, null, now()->subHour(), now()->addHours(2)]),
        'consecutive_sync_failures' => $pick([0, 0, 0, 1, 2, 3]),
        'error_message' => $maybe(20) ? 'Old error' : null,
    ]);

    $accounts = [];
    $balanceIds = [];
    $accountCount = $pick([1, 1, 1, 2]);
    foreach (range(1, $accountCount) as $index) {
        $account = Account::factory()->create([
            'user_id' => $user->id,
            'space_id' => $spaceId,
            'bank_id' => null,
            'banking_connection_id' => $connection->id,
            'name' => 'Crypto Portfolio',
            'external_account_id' => $maybe(6) ? $pick([null, '', '0']) : 'binance-portfolio',
            'currency_code' => $pick(['EUR', 'EUR', 'EUR', 'USD', 'GBP', 'JPY', 'CHF', 'ARS']),
        ]);
        $accounts[] = $account;
        foreach (['2026-11-20', '2026-11-29', '2026-11-30', '2026-12-01'] as $day) {
            if ($maybe(30)) {
                $balanceIds[] = AccountBalance::factory()->create([
                    'account_id' => $account->id,
                    'balance_date' => $day,
                    'balance' => mt_rand(0, 900000),
                    'invested_amount' => $maybe(50) ? mt_rand(0, 900000) : null,
                    'derived' => $maybe(20),
                ])->id;
            }
        }
    }
    $accountIds = array_map(fn (Account $account): string => $account->id, $accounts);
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
        $insert('account_balances', 'id', $balanceIds),
    ]));

    $steps = [];
    foreach (range(1, mt_rand(1, 4)) as $count) {
        $sent = [];
        $kind = $pick(['handle', 'handle', 'handle', 'handle', 'handle', 'historical', 'historical', 'death']);
        $run = [
            'kind' => $kind,
            'attempt' => $kind === 'historical' ? $pick([1, 1, 3]) : $pick([1, 1, 2]),
            'full_sync' => $maybe(15),
            'trigger' => $pick([BankingSyncTrigger::Scheduled, BankingSyncTrigger::Manual, BankingSyncTrigger::Command])->value,
            'account' => $accountIds[mt_rand(0, $accountCount - 1)],
        ];
        $answers = $planned = $replies($accountCount);
        $thrown = null;

        if ($kind === 'historical') {
            $job = new SyncBinanceHistoricalBalancesJob(Account::query()->findOrFail($run['account']));
            try {
                $job->handle(app(BinanceBalanceSyncService::class));
            } catch (Throwable $error) {
                $thrown = $error;
            }
            // The worker frees the unique lock once the job ends: it succeeded, or failed for good.
            if ($thrown === null || $run['attempt'] >= $job->tries) {
                if ($thrown !== null) {
                    $job->failed($thrown);
                }
                (new UniqueLock(app(CacheRepository::class)))->release($job);
            }
            $outcome = ['threw' => $classOf($thrown), 'message' => $message($thrown?->getMessage())];
        } else {
            $job = (new SyncBankingConnectionJob(BankingConnection::withTrashed()->find($connection->id), $run['full_sync'], BankingSyncTrigger::from($run['trigger'])))
                ->withFakeQueueInteractions();
            $job->job->attempts = $run['attempt'];

            if ($kind === 'death') {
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
            $outcome = ['threw' => $classOf($thrown), 'failed_itself' => $job->job->hasFailed()];
        }

        $steps[] = [
            'run' => $run,
            'answers' => $planned,
            'outcome' => $outcome,
            'sent' => $sent,
            'effects' => $effects($connection, $user, $accountIds),
        ];
    }

    // The rows carry the credentials encrypted with this run's APP_KEY: the replay encrypts them again with its own.
    $scenarios[] = ['connection' => $connection->id, 'user' => $user->id, 'api_token' => "test-binance-key-{$number}", 'api_secret' => $secret,
        'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode(['rates' => RATES, 'scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

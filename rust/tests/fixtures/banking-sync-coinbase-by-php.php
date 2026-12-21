<?php

/*
 * What PHP's `SyncBankingConnectionJob` makes of random Coinbase connections, for
 * `banking_sync_job_parity.rs`: a user (maybe deleted, maybe with a suppressed address) with a
 * Coinbase connection in any status, maybe backed off or out of retries, and one or two portfolio
 * accounts (maybe unkeyed, in EUR, USD, GBP, JPY, CHF or ARS) holding earlier balances, some a year
 * old. The connection's key is a CDP key name with its PEM EC key (PKCS#8 or SEC1, CRLF, text around
 * it, or one OpenSSL can't read), or an Ed25519 key id with its base64 secret (URL-safe, on a line of
 * its own, of the wrong length or empty), or one with the other's key. Each step is one run of the
 * sync job (attempt 1 or 2, full or not, any trigger) or the job dying outside `handle`; a run that
 * ended a job is followed by `failed()`, as the worker does.
 *
 * Recorded per step: how the run ended, what it sent to Coinbase (method, URL, and the JWT it
 * carried: its header and claims, the nonce's shape, `exp - nbf`, whether `nbf` is the wall clock,
 * and whether its signature verifies with the key's public half), and afterwards the connection,
 * its sync logs, the accounts' balances and the mails queued.
 *
 * Coinbase answers each endpoint from its own canned replies, in the order they are asked for: the
 * accounts (pages of fiat, stablecoin and crypto wallets, amounts as text or numbers, some empty,
 * negative or not numbers, some pages saying there is another), the best bids and asks (books with
 * both sides, one side, none, or an id that isn't text) and the daily candles (on the year's days,
 * closes as text or numbers, zero, missing, some without a time). Any reply may instead be an HTTP
 * error (400, which Coinbase answers an unlisted product id with, 401, 403, 404, 429, 5xx), a
 * timeout, or a payload it shouldn't send (not JSON, empty, a scalar, lists that aren't lists). A
 * 429 is retried after the backoff, which `Sleep::fake()` skips. The rates a conversion uses come
 * from a fixed table, answered apart.
 *
 * No provider is reached: every outbound request is answered by the fake, one past an endpoint's
 * replies with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-coinbase-by-php.php \
 *         > rust/tests/fixtures/banking-sync-coinbase-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\BankingSyncTrigger;
use App\Jobs\SyncBankingConnectionJob;
use App\Mail\BankingConnectionAuthFailedEmail;
use App\Mail\BankingConnectionExpiredEmail;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\BankingConnection;
use App\Models\SuppressedEmailAddress;
use App\Models\User;
use App\Services\Banking\Sync\BankingConnectionSyncerFactory;
use Firebase\JWT\JWT;
use Firebase\JWT\Key;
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
require __DIR__.'/coinbase-keys.php';

mt_srand(20261221);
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
/** What the step sent to Coinbase. */
$sent = [];
/** The key the connection signs with, to verify each JWT with its public half. */
$key = null;
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent, &$key) {
    if (str_contains($request->url(), 'currency-api')) {
        return Http::response(RATES);
    }
    $sent[] = ['method' => $request->method(), 'url' => $request->url(), 'jwt' => jwtOf($request, $key)];
    $endpoint = match (true) {
        str_contains($request->url(), '/api/v3/brokerage/accounts') => 'accounts',
        str_contains($request->url(), '/api/v3/brokerage/best_bid_ask') => 'books',
        str_contains($request->url(), '/candles') => 'candles',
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

/** A wallet: fiat, stablecoin, crypto or an asset nothing prices; amounts loose, a field sometimes off. */
$wallet = function () use ($pick, $maybe): array {
    $currency = $pick(['BTC', 'BTC', 'ETH', 'SOL', 'EUR', 'USD', 'GBP', 'CHF', 'USDC', 'USDT', 'EURC', 'DAI', 'PEPE', 'NOPE', 'btc', 'ARS']);
    $wallet = [
        'uuid' => 'cb-'.mt_rand(1, 999),
        'currency' => $currency,
        'available_balance' => ['value' => $pick(['0.5', '10', '0', '-1', 'abc', '1234.5678', '2.0', 3, 0.25]), 'currency' => $currency],
        'hold' => ['value' => $pick(['0', '0', '0.00', '1.5', 2]), 'currency' => $currency],
        'type' => 'ACCOUNT_TYPE_CRYPTO',
    ];
    if ($maybe(4)) {
        $wallet['currency'] = $pick([null, '', 5, true]);
    }
    if ($maybe(4)) {
        $wallet['available_balance'] = $pick([null, '12', ['value' => null]]);
    }
    if ($maybe(3)) {
        unset($wallet['hold']);
    }

    return $wallet;
};

/** A page of accounts, sometimes saying there is another (a cursor that may be falsy). */
$page = fn (): array => [
    'accounts' => array_map(fn () => $wallet(), range(1, $pick([0, 1, 2, 2, 3, 4]))),
    'has_next' => $maybe(12) ? $pick([true, 1, 'yes']) : false,
    'cursor' => $pick(['', 'next page', 'c-2', '0', 7]),
    'size' => 1,
];

/** Books for some products: both sides, one side, an empty side, an id that isn't text. */
$books = function () use ($pick, $maybe): array {
    $books = collect(['BTC-EUR', 'BTC-USD', 'ETH-EUR', 'ETH-USD', 'SOL-USD', 'PEPE-USD', 'BTC-GBP', 'ARS-USD', 'BTC-JPY', 'ETH-CHF'])
        ->filter(fn (): bool => $maybe(55))
        ->map(fn (string $id): array => [
            'product_id' => $id,
            'bids' => $maybe(90) ? [['price' => $pick(['100.5', '80000', '0', 2500, 'x']), 'size' => '1']] : [],
            'asks' => $maybe(90) ? [['price' => $pick(['101.5', '80010', '0', 2600]), 'size' => '1']] : $pick([[], 'none']),
        ])->values()->all();
    if ($maybe(4)) {
        $books[] = ['product_id' => $pick(['', null, false, 5]), 'bids' => [['price' => '3']]];
    }

    return $books;
};

/** A day's candle: on one of the year's month days or another day, closes loose, some without a time. */
$candles = fn (): array => array_map(fn (): array => array_filter([
    'start' => $maybe(95)
        ? (string) Carbon::parse('2025-12-01')->addMonthsNoOverflow(mt_rand(0, 10))->addDays($pick([0, 0, 0, 1]))->addHours($pick([0, 0, 13]))->getTimestamp()
        : $pick(['absent', null, 'abc']),
    'close' => $pick(['100.00', '2500.5', '0', 0.5, 'x', 'absent']),
], fn (mixed $value): bool => $value !== 'absent'), range(1, $pick([0, 1, 3, 6])));

/** A reply that isn't what was asked for: an error, a timeout or a payload it shouldn't send. */
$failure = fn (string $endpoint): array => $pick([
    ['kind' => 'status', 'status' => 400, 'json' => ['error' => 'INVALID_ARGUMENT', 'message' => 'invalid product_id provided']],
    ['kind' => 'status', 'status' => 400, 'json' => ['error' => 'INVALID_ARGUMENT', 'message' => 'invalid product_id provided']],
    ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'unauthorized']],
    ['kind' => 'status', 'status' => 403, 'json' => []],
    ['kind' => 'status', 'status' => 404, 'json' => ['error' => 'NOT_FOUND']],
    ['kind' => 'status', 'status' => 429, 'json' => ['error' => 'rate limit']],
    ['kind' => 'status', 'status' => 500, 'json' => ['error' => 'internal']],
    ['kind' => 'status', 'status' => 503, 'json' => []],
    ['kind' => 'timeout'],
    ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
    ['kind' => 'raw', 'status' => 200, 'body' => ''],
    ['kind' => 'raw', 'status' => 200, 'body' => '5'],
    ['kind' => 'raw', 'status' => 200, 'body' => '"text"'],
    ...match ($endpoint) {
        'accounts' => [
            ['kind' => 'status', 'status' => 200, 'json' => ['has_next' => false]],
            ['kind' => 'status', 'status' => 200, 'json' => ['accounts' => 'none']],
            ['kind' => 'status', 'status' => 200, 'json' => ['accounts' => [5, 'x', null]]],
        ],
        'books' => [
            ['kind' => 'status', 'status' => 200, 'json' => ['pricebooks' => 'none']],
            ['kind' => 'status', 'status' => 200, 'json' => ['pricebooks' => [['product_id' => ['BTC'], 'bids' => []]]]],
        ],
        default => [
            ['kind' => 'status', 'status' => 200, 'json' => ['candles' => 'none']],
            ['kind' => 'status', 'status' => 200, 'json' => []],
        ],
    },
]);

/** Each endpoint's replies to a run, some of them failures; a 429 comes on top of the reply it delays. */
$replies = function (int $accounts) use ($pick, $maybe, $ok, $page, $books, $candles, $failure): array {
    $replies = [
        'accounts' => array_map(fn () => $ok($page()), range(1, 2 * $accounts)),
        'books' => array_map(fn () => $ok(['pricebooks' => $books()]), range(1, 3 * $accounts)),
        'candles' => array_map(fn () => $ok(['candles' => $candles()]), range(1, 6 * $accounts)),
    ];
    foreach (range(1, $pick([0, 0, 1, 1, 2, 3])) as $count) {
        if ($count === 0) {
            continue;
        }
        $endpoint = $pick(['accounts', 'books', 'books', 'candles', 'candles']);
        $failed = $failure($endpoint);
        $at = mt_rand(0, min(count($replies[$endpoint]) - 1, $endpoint === 'candles' ? 4 : 2));
        array_splice($replies[$endpoint], $at, ($failed['status'] ?? 0) === 429 ? 0 : 1, [$failed]);
    }
    if ($maybe(6)) {
        $endpoint = $pick(['accounts', 'books', 'candles']);
        $replies[$endpoint] = array_merge(array_fill(0, $pick([1, 3, 4]), ['kind' => 'status', 'status' => 429, 'json' => ['error' => 'rate limit']]), $replies[$endpoint]);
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

/** The rows the job reads and writes. */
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
    ];
};

$statuses = BankingConnectionStatus::cases();
$scenarios = [];

for ($number = 1; $number <= 300; $number++) {
    DB::beginTransaction();
    Cache::flush();
    $user = User::factory()->onboarded()->create(['email' => "coinbase{$number}@example.com", 'currency_code' => $pick(['EUR', 'EUR', 'USD'])]);
    if ($maybe(8)) {
        SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => 'bounce', 'suppressed_at' => now()]);
    }
    $spaceId = $user->activeSpace()->id;
    $key = coinbaseKey($pick, $number);
    $connection = BankingConnection::factory()->coinbase()->create([
        'user_id' => $user->id,
        'space_id' => $spaceId,
        'api_token' => $key['name'],
        'api_secret' => $key['secret'],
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
            'external_account_id' => $maybe(6) ? $pick([null, '', '0']) : 'coinbase-portfolio',
            'currency_code' => $pick(['EUR', 'EUR', 'EUR', 'USD', 'USD', 'GBP', 'JPY', 'CHF', 'ARS']),
        ]);
        $accounts[] = $account;
        foreach (['2025-11-01', '2025-12-01', '2026-11-01', '2026-11-30', '2026-12-01'] as $day) {
            if ($maybe(25)) {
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
        $kind = $pick(['handle', 'handle', 'handle', 'handle', 'handle', 'death']);
        $run = [
            'kind' => $kind,
            'attempt' => $pick([1, 1, 2]),
            'full_sync' => $maybe(15),
            'trigger' => $pick([BankingSyncTrigger::Scheduled, BankingSyncTrigger::Manual, BankingSyncTrigger::Command])->value,
        ];
        $answers = $planned = $replies($accountCount);
        $thrown = null;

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

        $steps[] = [
            'run' => $run,
            'answers' => $planned,
            'outcome' => ['threw' => $classOf($thrown), 'failed_itself' => $job->job->hasFailed()],
            'sent' => $sent,
            'effects' => $effects($connection, $user, $accountIds),
        ];
    }

    // The rows carry the credentials encrypted with this run's APP_KEY: the replay encrypts them again with its own.
    $scenarios[] = ['connection' => $connection->id, 'user' => $user->id, 'api_token' => $key['name'], 'api_secret' => $key['secret'],
        'public_key' => $key['public'], 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode(['rates' => RATES, 'scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

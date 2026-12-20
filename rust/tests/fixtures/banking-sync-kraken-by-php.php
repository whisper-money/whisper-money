<?php

/*
 * What PHP's `SyncBankingConnectionJob` makes of random Kraken connections, for
 * `banking_sync_job_parity.rs`: a user (maybe deleted, maybe with a suppressed address) with a
 * Kraken connection in any status, maybe backed off or out of retries, maybe with a ledger cursor,
 * and one or two portfolio accounts (maybe unkeyed, in EUR, USD, GBP, CHF or JPY) holding earlier
 * balances and invested amounts. Each step is one run of the job (attempt 1 or 2, full or not, any
 * trigger) with Kraken answering from canned replies, or the job dying outside `handle`. A run that
 * ended the job is followed by `failed()`, as the worker does.
 *
 * Recorded per step: how the run ended, what it sent to Kraken (method, URL, API key, the form
 * body without its nonce, and whether API-Sign signs that body and nonce with the secret), and
 * afterwards the connection with its ledger cursor, its sync logs, the accounts' balances with
 * their invested amounts, the mails queued.
 *
 * Kraken answers in the order a sync asks, per account: the ticker (some pairs, legacy and plain
 * names), the balances (staked, legacy and unknown assets, amounts as text or numbers, some empty
 * or negative), then the deposit and withdrawal ledgers, a page of 50 followed by the rest when
 * the count says there is more. Any reply may instead be an HTTP error (401, 403, 404, 400, 429,
 * 5xx), a timeout, an error Kraken lists inside a 200 (auth, rate limit, outage, anything else,
 * several at once), or a payload it shouldn't send (not JSON, a scalar result, a ledger that isn't
 * a list, a pair or entry missing a field). A 429, sent or listed, is retried after the backoff,
 * which `Sleep::fake()` skips. Some secrets aren't valid base64, which PHP decodes leniently. The
 * rates a conversion uses come from a fixed table, answered apart from Kraken's replies.
 *
 * Not fuzzed: an `error` that isn't a list, whose `TypeError` PHP raises inside `retry()`, where
 * the `when:` closure only takes an `Exception` and fails on it in turn.
 *
 * No provider is reached: every outbound request is answered by the fake, one past the replies
 * with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-kraken-by-php.php \
 *         > rust/tests/fixtures/banking-sync-kraken-by-php.json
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

mt_srand(20261230);
Carbon::setTestNow('2026-12-01 10:20:00');
config(['cache.default' => 'array']);
Mail::fake();
Queue::fake();
Sleep::fake();

/** The rates the currency API answers with, whichever day and base: some pairs are missing. */
const RATES = [
    'eur' => ['eur' => 1, 'usd' => 1.08, 'gbp' => 0.85, 'btc' => 0.0000125, 'eth' => 0.0004, 'doge' => 6.5, 'dot' => 0.2],
    'usd' => ['usd' => 1, 'eur' => 0.925, 'jpy' => 151.3, 'btc' => 0.0000115, 'sol' => 0.006],
    'gbp' => ['gbp' => 1, 'eur' => 1.17],
    'jpy' => ['jpy' => 1, 'usd' => 0.0066],
];

/** The provider's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to the provider. */
$sent = [];
/** The secret the connection signs with. */
$secret = '';
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent, &$secret) {
    if (str_contains($request->url(), 'currency-api')) {
        return Http::response(RATES);
    }
    $body = $request->body();
    $signed = null;
    if ($request->method() === 'POST') {
        parse_str($body, $fields);
        $path = parse_url($request->url(), PHP_URL_PATH);
        $expected = base64_encode(hash_hmac('sha512', $path.hash('sha256', ($fields['nonce'] ?? '').$body, true), base64_decode($secret), true));
        $signed = ($request->header('API-Sign')[0] ?? null) === $expected;
    }
    $sent[] = [
        'method' => $request->method(),
        'url' => $request->url(),
        'api-key' => $request->header('API-Key')[0] ?? null,
        'body' => preg_replace('/^nonce=\d+&?/', '', $body),
        'signed' => $signed,
    ];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status'], $answer['headers'] ?? []),
    };
});

$ok = fn (mixed $result): array => ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => $result]];

/** Kraken's ticker: some pairs, legacy and plain names. */
$ticker = fn () => collect([
    'XXBTZEUR' => '80000.5', 'XXBTZUSD' => '86000', 'XETHZEUR' => '2500.25', 'XETHZUSD' => '2700',
    'DOTEUR' => '5.1', 'DOTUSD' => '5.5', 'SOLUSD' => '150', 'PEPEEUR' => '0.00001', 'ADAGBP' => '0.4', 'XXDGZUSD' => '0.15',
])->filter(fn (): bool => $maybe(60))->map(fn (string $price): array => ['c' => [$price, '1.0'], 'a' => ['1', '1', '1.0']])->all();

/** The account's balances: staked, legacy and unknown assets. */
$balances = fn () => collect(['XXBT', 'XBT.M', 'XETH', 'ETH2.S', 'DOT', 'DOT.S', 'SOL', 'XXDG', 'ZEUR', 'ZUSD', 'ZGBP', 'EUR.HOLD', 'USD.HOLD', 'PEPE', 'ZJPY', 'NEWCOIN'])
    ->filter(fn (): bool => $maybe(25))
    ->mapWithKeys(fn (string $asset): array => [$asset => $pick(['0.5', '10', '0', '0.0000000000', '-1', 'abc', '1234.5678', 3, 0.25])])
    ->all();

/** A ledger entry, at a time before or after the rate provider's first day. */
$entry = fn (string $kind) => [
    'refid' => 'R'.mt_rand(1, 99999),
    'time' => $pick([mt_rand(1_709_400_000, 1_764_500_000) + $pick([0, 0.25, 0.5, 0.9999]), mt_rand(1_600_000_000, 1_709_000_000) + 0.5, (string) mt_rand(1_709_400_000, 1_764_500_000)]),
    'type' => $kind,
    'subtype' => $pick(['', '', 'spottostaking']),
    'asset' => $pick(['ZEUR', 'ZEUR', 'ZUSD', 'XXBT', 'XETH', 'DOT', 'DOT.S', 'SOL', 'XXDG', 'PEPE', 'ZGBP', 'NEWCOIN']),
    'amount' => ($kind === 'withdrawal' ? '-' : '').$pick(['100.0', '0.01', '2.5', '1000', '0']),
    'fee' => '0',
];

/** A type's ledger, a page of 50 followed by the rest when the count says there is more. */
$ledger = function (string $kind) use ($pick, $maybe, $entry, $ok): array {
    if ($maybe(10)) {
        $rows = array_map(fn () => $entry($kind), range(1, 50));
        $rest = array_map(fn () => $entry($kind), range(1, $pick([1, 3])));
        $key = fn (int $at) => 'L'.$kind[0].$at.'-'.mt_rand(1000, 9999);

        return [
            $ok(['ledger' => array_combine(array_map($key, range(1, 50)), $rows), 'count' => 50 + count($rest)]),
            $ok(['ledger' => array_combine(array_map($key, range(51, 50 + count($rest))), $rest), 'count' => 50 + count($rest)]),
        ];
    }
    $count = $pick([0, 0, 1, 2, 3]);
    $rows = $count === 0 ? [] : array_combine(array_map(fn (int $at) => 'L'.$kind[0].$at.'-'.mt_rand(1000, 9999), range(1, $count)), array_map(fn () => $entry($kind), range(1, $count)));

    return [$ok($pick([['ledger' => $rows, 'count' => $count], ['ledger' => $rows, 'count' => $count], ['ledger' => $rows], ['count' => 0]]))];
};

/** An error Kraken lists inside a 200. */
$listed = fn (array $errors): array => ['kind' => 'status', 'status' => 200, 'json' => ['error' => $errors]];

/** A reply that isn't what was asked for: an error, a timeout or a payload it shouldn't send. */
$failure = fn (): array => $pick([
    ['kind' => 'status', 'status' => 401, 'json' => ['error' => ['EAPI:Invalid key']]],
    ['kind' => 'status', 'status' => 403, 'json' => ['message' => 'Forbidden']],
    ['kind' => 'status', 'status' => 404, 'json' => []],
    ['kind' => 'status', 'status' => 400, 'json' => ['error' => ['EGeneral:Invalid arguments']]],
    ['kind' => 'status', 'status' => 429, 'json' => ['error' => ['EAPI:Rate limit exceeded']]],
    ['kind' => 'status', 'status' => 500, 'json' => ['error' => []]],
    ['kind' => 'status', 'status' => 503, 'json' => []],
    ['kind' => 'timeout'],
    $listed(['EAPI:Invalid key']),
    $listed(['EAPI:Invalid signature']),
    $listed(['EGeneral:Permission denied']),
    $listed(['EAPI:Rate limit exceeded']),
    $listed(['EGeneral:Too many requests']),
    $listed(['EService:Unavailable']),
    $listed(['EService:Busy']),
    $listed(['EGeneral:Internal error']),
    $listed(['EQuery:Unknown asset pair']),
    $listed(['EGeneral:Invalid arguments', 'EService:Busy']),
    $listed(['EService:Busy', 'EAPI:Invalid key']),
    $listed(['x' => 'EService:Busy']),
    ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
    ['kind' => 'raw', 'status' => 200, 'body' => ''],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => 5]],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => 'text']],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => ['ledger' => 'none', 'count' => 1]]],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => ['XXBTZEUR' => ['a' => ['1']]]]],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => ['XXBTZEUR' => ['c' => []]]]],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => ['ledger' => ['L1' => ['asset' => 'ZEUR', 'time' => 1_750_000_000]], 'count' => 1]]],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => ['ledger' => [['asset' => 'ZEUR', 'amount' => '5', 'time' => 1_750_000_000.5]], 'count' => 1]]],
    ['kind' => 'status', 'status' => 200, 'json' => ['result' => ['ZEUR' => '10']]],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => null, 'result' => null]],
]);

/** Whether a reply is retried: a 429 Kraken sends or lists. */
$retried = fn (array $answer): bool => ($answer['status'] ?? 0) === 429
    || array_intersect($answer['json']['error'] ?? [], ['EAPI:Rate limit exceeded', 'EGeneral:Too many requests']) !== [];

/** Kraken's replies to a run, in the order it asks, some of them failures. */
$replies = function (int $accounts) use ($pick, $maybe, $ticker, $balances, $ledger, $ok, $failure, $retried): array {
    $replies = [];
    foreach (range(1, $accounts) as $account) {
        $replies[] = $ok($ticker());
        $replies[] = $ok($maybe(5) ? [] : $balances());
        array_push($replies, ...$ledger('deposit'), ...$ledger('withdrawal'));
    }
    $failures = $pick([0, 0, 0, 1, 1, 2]);
    for ($count = 0; $count < $failures; $count++) {
        $failed = $failure();
        // A 429 is retried, so it comes on top of the reply it delays; anything else ends the run.
        array_splice($replies, mt_rand(0, count($replies) - 1), $retried($failed) ? 0 : 1, [$failed]);
    }
    if ($maybe(8)) {
        $replies = array_merge(array_fill(0, $pick([1, 3, 4]), $pick([
            ['kind' => 'status', 'status' => 429, 'json' => ['error' => ['EAPI:Rate limit exceeded']]],
            ['kind' => 'status', 'status' => 200, 'json' => ['error' => ['EAPI:Rate limit exceeded']]],
        ])), $replies);
    }
    if ($maybe(10)) {
        $replies = array_slice($replies, 0, mt_rand(0, count($replies)));
    }

    return $replies;
};

/** A secret: base64 mostly, sometimes text PHP decodes leniently. */
$secretFor = fn (int $number): string => $pick([
    base64_encode("test-kraken-secret-{$number}"),
    base64_encode("test-kraken-secret-{$number}"),
    base64_encode(implode('', array_map(fn (): string => chr(mt_rand(0, 255)), range(1, 64)))),
    "not base64! secret #{$number}",
    'YWJj=ZGVm',
    'QUJD',
    'QUJ',
    '',
]);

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
    $invested = DB::table('account_balances')->whereIn('account_id', $accountIds)->orderBy('account_id')->orderBy('balance_date')->get()
        ->map(fn (object $balance): array => [$balance->account_id, $balance->balance_date, $balance->invested_amount === null ? null : (int) $balance->invested_amount])->all();

    return [
        'connection' => [
            'status' => $row->status,
            'error_message' => $row->error_message,
            'rate_limited_until' => $row->rate_limited_until,
            'consecutive_sync_failures' => (int) $row->consecutive_sync_failures,
            'last_synced_at' => $row->last_synced_at,
            'ledger_synced_until' => $row->ledger_synced_until,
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
    $user = User::factory()->onboarded()->create(['email' => "kraken{$number}@example.com", 'currency_code' => $pick(['EUR', 'EUR', 'USD'])]);
    if ($maybe(8)) {
        SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => 'bounce', 'suppressed_at' => now()]);
    }
    $spaceId = $user->activeSpace()->id;
    $secret = $secretFor($number);
    $connection = BankingConnection::factory()->kraken()->create([
        'user_id' => $user->id,
        'space_id' => $spaceId,
        'api_token' => "test-kraken-key-{$number}",
        'api_secret' => $secret,
        'ledger_synced_until' => $pick([null, null, Carbon::createFromTimestamp(1_750_000_000), Carbon::createFromTimestamp(1_764_000_000), Carbon::createFromTimestamp(1_600_000_000)]),
        'status' => $pick([...$statuses, ...array_fill(0, 6, BankingConnectionStatus::Active), BankingConnectionStatus::Error, BankingConnectionStatus::Error]),
        'last_synced_at' => $pick([null, now()->subHours(6), now()->subDays(2), now()->subMonths(3)]),
        'rate_limited_until' => $pick([null, null, null, null, null, null, now()->subHour(), now()->addHours(2)]),
        'consecutive_sync_failures' => $pick([0, 0, 0, 1, 2, 3]),
        'error_message' => $maybe(20) ? 'Old error' : null,
    ]);

    $accountIds = [];
    $balanceIds = [];
    $accountCount = $pick([1, 1, 1, 2]);
    foreach (range(1, $accountCount) as $index) {
        $account = Account::factory()->create([
            'user_id' => $user->id,
            'space_id' => $spaceId,
            'bank_id' => null,
            'banking_connection_id' => $connection->id,
            'name' => 'Crypto Portfolio',
            'external_account_id' => $maybe(6) ? $pick([null, '', '0']) : 'kraken-portfolio',
            'currency_code' => $pick(['EUR', 'EUR', 'EUR', 'USD', 'GBP', 'CHF', 'JPY']),
        ]);
        $accountIds[] = $account->id;
        foreach (['2026-11-20', '2026-11-30', '2026-12-01'] as $day) {
            if ($maybe(35)) {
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
        $run = [
            'kind' => $maybe(8) ? 'death' : 'handle',
            'attempt' => $pick([1, 1, 2]),
            'full_sync' => $maybe(15),
            'trigger' => $pick([BankingSyncTrigger::Scheduled, BankingSyncTrigger::Manual, BankingSyncTrigger::Command])->value,
        ];
        $answers = $planned = $replies($accountCount);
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
    $scenarios[] = ['connection' => $connection->id, 'user' => $user->id, 'api_token' => "test-kraken-key-{$number}", 'api_secret' => $secret,
        // PHP's own signature of a fixed request, which the replay's signing must give too.
        'signature' => base64_encode(hash_hmac('sha512', '/0/private/Balance'.hash('sha256', '1nonce=1', true), base64_decode($secret), true)),
        'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode(['rates' => RATES, 'scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

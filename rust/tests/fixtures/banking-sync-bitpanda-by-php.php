<?php

/*
 * What PHP's `SyncBankingConnectionJob` makes of random Bitpanda connections, for
 * `banking_sync_job_parity.rs`: a user (maybe deleted, maybe with a suppressed address, in EUR or
 * USD) with a Bitpanda connection in any status, maybe backed off or out of retries, and one or two
 * portfolio accounts (maybe unkeyed, in EUR, USD, GBP or CHF) holding earlier balances. Each step is
 * one run of the job (attempt 1 or 2, full or not, any trigger) with Bitpanda answering from canned
 * replies, or the job dying outside `handle`. A run that ended the job is followed by `failed()`,
 * as the worker does.
 *
 * Recorded per step: how the run ended, what it sent to Bitpanda (method, URL with its query, and
 * API key), and afterwards the connection, its sync logs, the accounts' balances with their invested
 * amounts, the mails queued.
 *
 * Bitpanda answers in the order a sync asks: pages of fiat deposits and withdrawals (finished or
 * not, amounts as text or numbers, in any fiat, with or without a next cursor), the ticker (assets
 * quoted in some fiats only), the crypto wallets (empty, deleted, unnamed or unpriced ones too) and
 * the fiat wallets. Any reply may instead be an error (401, 403, 404, 400, 429 with or without
 * Retry-After, 5xx), a timeout, or a payload it shouldn't send (not JSON, a scalar, `data` that
 * isn't a list or missing). A 429 is retried after the backoff, which `Sleep::fake()` skips. The
 * rates a conversion uses come from a fixed table, answered apart from Bitpanda's replies.
 *
 * No provider is reached: every outbound request is answered by the fake, one past the replies
 * with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-bitpanda-by-php.php \
 *         > rust/tests/fixtures/banking-sync-bitpanda-by-php.json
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

mt_srand(20261228);
Carbon::setTestNow('2026-12-01 10:20:00');
config(['cache.default' => 'array']);
Mail::fake();
Queue::fake();
Sleep::fake();

/** The rates the currency API answers with, whichever day and base: some pairs are missing. */
const RATES = [
    'eur' => ['eur' => 1, 'usd' => 1.08, 'gbp' => 0.85],
    'usd' => ['usd' => 1, 'eur' => 0.925, 'jpy' => 151.3],
];

/** The provider's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to the provider. */
$sent = [];
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent) {
    if (str_contains($request->url(), 'currency-api')) {
        return Http::response(RATES);
    }
    $sent[] = ['method' => $request->method(), 'url' => $request->url(), 'x-api-key' => $request->header('X-Api-Key')[0] ?? null];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status'], $answer['headers'] ?? []),
    };
});

/** A fiat transaction as Bitpanda lists it. */
$transaction = fn (string $kind) => ['type' => 'fiat_wallet_transaction', 'id' => 'tx-'.mt_rand(1, 99999), 'attributes' => array_filter([
    'status' => $pick(['finished', 'finished', 'finished', 'pending', 'canceled', null]),
    'amount' => $maybe(95) ? $pick(['100.00', '50.5', '1234.56', '0', '-5', 250, 75.25, 'abc', '12abc']) : null,
    'fiat_id' => $maybe(90) ? $pick(['EUR', 'EUR', 'eur', 'USD', 'GBP', 'CHF', '']) : null,
    'type' => $kind,
], fn (mixed $value): bool => $value !== null)];

/** A page of fiat transactions, pointing at the next one when there is one. */
$page = function (string $kind, bool $hasNext) use ($pick, $maybe, $transaction): array {
    $page = ['data' => ! $hasNext && $maybe(10) ? $pick([[], null]) : array_map(fn () => $transaction($kind), range(1, $pick([1, 2, 3])))];
    if ($hasNext) {
        $page['meta'] = ['next_cursor' => $pick(['cursor-abc==', 'c/2+x y', 12345])];
    } elseif ($maybe(80)) {
        $page['meta'] = $pick([['next_cursor' => null], ['next_cursor' => ''], ['next_cursor' => '0'], ['total_count' => 3]]);
    }

    return $page;
};

/** Bitpanda's ticker: every asset quoted in some fiats. */
$ticker = fn () => collect(['BTC' => ['EUR' => '56911.68', 'USD' => '67150.45', 'GBP' => '48000.1'], 'ETH' => ['USD' => '3500.10'], 'PAXG' => ['EUR' => '1900.5', 'CHF' => '1850'], 'DOGE' => 'n/a', 'ADA' => ['EUR' => null, 'USD' => '0.45']])
    ->filter(fn (): bool => $maybe(80))->all();

/** The crypto wallets. */
$wallets = fn () => ['data' => array_map(fn (): array => ['type' => 'wallet', 'id' => 'w-'.mt_rand(1, 9999), 'attributes' => [
    'cryptocoin_id' => '1',
    'cryptocoin_symbol' => $pick(['BTC', 'BTC', 'ETH', 'PAXG', 'DOGE', 'ADA', 'XRP', '', null]),
    'balance' => $pick(['0.5', '0.00000000', '-1', '1.23456789', 2, 'abc', '0.0001']),
    'is_default' => $maybe(50),
    'name' => 'Wallet',
    'deleted' => $pick([false, false, false, true, 0, 1]),
]], range(0, $pick([0, 1, 2, 4])))];

/** The fiat wallets. */
$fiatWallets = fn () => ['data' => array_map(fn (): array => ['type' => 'fiat_wallet', 'id' => 'f-'.mt_rand(1, 9999), 'attributes' => [
    'fiat_id' => '1',
    'fiat_symbol' => $pick(['EUR', 'eur', 'USD', 'GBP', 'CHF', 'JPY', '', null]),
    'balance' => $pick(['100.00', '0.00', '-3', '25.5', 40, 'abc']),
    'name' => 'Fiat',
]], range(0, $pick([0, 1, 2, 3])))];

$ok = fn (array $json): array => ['kind' => 'status', 'status' => 200, 'json' => $json];

/** A reply that isn't what was asked for: an error, a timeout or a payload it shouldn't send. */
$failure = fn (): array => $pick([
    ['kind' => 'status', 'status' => 401, 'json' => ['errors' => [['status' => 401, 'title' => 'Unauthorized']]]],
    ['kind' => 'status', 'status' => 403, 'json' => ['message' => 'Forbidden']],
    ['kind' => 'status', 'status' => 404, 'json' => ['error' => 'not_found']],
    ['kind' => 'status', 'status' => 400, 'json' => ['errors' => [['code' => 'bad']]]],
    ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
    ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
    ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests'], 'headers' => ['Retry-After' => '120']],
    ['kind' => 'status', 'status' => 500, 'json' => ['message' => 'Internal error']],
    ['kind' => 'status', 'status' => 503, 'json' => []],
    ['kind' => 'timeout'],
    ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
    ['kind' => 'raw', 'status' => 200, 'body' => ''],
    ['kind' => 'raw', 'status' => 200, 'body' => '5'],
    ['kind' => 'raw', 'status' => 200, 'body' => '"text"'],
    ['kind' => 'status', 'status' => 200, 'json' => ['data' => 'none']],
    ['kind' => 'status', 'status' => 200, 'json' => ['data' => 7]],
    ['kind' => 'status', 'status' => 200, 'json' => ['meta' => []]],
    ['kind' => 'status', 'status' => 200, 'json' => ['a', 'b']],
]);

/** Bitpanda's replies to a run, in the order it asks, some of them failures. */
$replies = function (int $accounts) use ($pick, $maybe, $page, $ticker, $wallets, $fiatWallets, $ok, $failure): array {
    $replies = [];
    foreach (range(1, $accounts) as $account) {
        foreach (['deposit', 'withdrawal'] as $kind) {
            $pages = $pick([1, 1, 2]);
            foreach (range(1, $pages) as $number) {
                $replies[] = $ok($page($kind, $number < $pages));
            }
        }
        $replies[] = $ok($ticker());
        $replies[] = $ok($wallets());
        $replies[] = $ok($fiatWallets());
    }
    $failures = $pick([0, 0, 0, 1, 1, 2]);
    for ($count = 0; $count < $failures; $count++) {
        $failed = $failure();
        // A 429 is retried, so it comes on top of the reply it delays; anything else ends the run.
        array_splice($replies, mt_rand(0, count($replies) - 1), ($failed['status'] ?? 0) === 429 ? 0 : 1, [$failed]);
    }
    if ($maybe(10)) {
        $replies = array_merge(array_fill(0, $pick([1, 3, 4]), ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']]), $replies);
    }
    if ($maybe(10)) {
        $replies = array_slice($replies, 0, mt_rand(0, count($replies)));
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
    $user = User::factory()->onboarded()->create(['email' => "bitpanda{$number}@example.com", 'currency_code' => $pick(['EUR', 'EUR', 'USD'])]);
    if ($maybe(8)) {
        SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => 'bounce', 'suppressed_at' => now()]);
    }
    $spaceId = $user->activeSpace()->id;
    $connection = BankingConnection::factory()->bitpanda()->create([
        'user_id' => $user->id,
        'space_id' => $spaceId,
        'api_token' => "test-bitpanda-key-{$number}",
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
            'external_account_id' => $maybe(6) ? $pick([null, '', '0']) : 'bitpanda-portfolio',
            'currency_code' => $pick(['EUR', 'EUR', 'EUR', 'USD', 'GBP', 'CHF']),
        ]);
        $accountIds[] = $account->id;
        foreach (['2026-11-20', '2026-11-30', '2026-12-01'] as $day) {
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
    $scenarios[] = ['connection' => $connection->id, 'user' => $user->id, 'api_token' => "test-bitpanda-key-{$number}", 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode(['rates' => RATES, 'scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

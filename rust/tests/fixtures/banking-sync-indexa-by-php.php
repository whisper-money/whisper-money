<?php

/*
 * What PHP's `SyncBankingConnectionJob` makes of random Indexa Capital connections, for
 * `banking_sync_job_parity.rs`: a user (maybe deleted, maybe with a suppressed address, in EUR or
 * USD) with an Indexa connection in any status, maybe backed off or out of retries, and one to three
 * portfolio accounts (maybe unkeyed, in EUR or USD) holding earlier balances. Each step is one run
 * of the job (attempt 1 or 2, full or not, any trigger) with Indexa answering from canned replies,
 * or the job dying outside `handle`. A run that ended the job is followed by `failed()`, as the
 * worker does.
 *
 * Recorded per step: how the run ended, what it sent to Indexa (method, URL and token), and
 * afterwards the connection, its sync logs, the accounts' balances with their invested amounts, the
 * mails queued.
 *
 * Indexa answers each performance request with daily portfolio values (days before, on and after
 * the last recorded balance, values as numbers or text, with or without a return) and net amounts
 * (for some days, none, or a list), with errors (401, 403, 404, 429, 5xx), by timing out, or with
 * payloads it shouldn't send (not JSON, a scalar, portfolios that aren't a list). The rates an
 * invested amount is converted with come from a fixed table, answered apart from Indexa's replies.
 *
 * No provider is reached: every outbound request is answered by the fake, one past the replies
 * with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-indexa-by-php.php \
 *         > rust/tests/fixtures/banking-sync-indexa-by-php.json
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

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261223);
Carbon::setTestNow('2026-12-01 10:20:00');
config(['cache.default' => 'array']);
Mail::fake();
Queue::fake();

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
    $sent[] = ['method' => $request->method(), 'url' => $request->url(), 'x-auth-token' => $request->header('X-AUTH-TOKEN')[0] ?? null];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status'], $answer['headers'] ?? []),
    };
});

$days = ['2026-11-20', '2026-11-25', '2026-11-28', '2026-11-29', '2026-11-30', '2026-12-01', '2025-06-30'];

/** One day of a portfolio as Indexa lists it. */
$entry = fn () => $maybe(3) ? 'not an entry' : array_filter([
    'date' => $maybe(93) ? $pick($days) : null,
    'total_amount' => $maybe(93) ? $pick([15234.56, 10000, 0, '9876.54', '12.3', 'abc', -50.5]) : null,
    'return' => $maybe(50) ? $pick([500.25, -120, 0, '33.3']) : null,
    'cash_amount' => $maybe(30) ? 300.0 : null,
], fn (mixed $value): bool => $value !== null);

/** One reply of Indexa, whichever request it lands on. */
$answer = function () use ($pick, $maybe, $entry, $days): array {
    $roll = mt_rand(1, 100);
    if ($roll <= 65) {
        $performance = [];
        if ($maybe(90)) {
            $performance['portfolios'] = array_map(fn () => $entry(), range(1, $pick([0, 1, 2, 3, 5])));
        }
        if ($maybe(55)) {
            $performance['net_amounts'] = $maybe(10) ? [100, 200] : collect($days)
                ->filter(fn (): bool => $maybe(60))
                ->mapWithKeys(fn (string $day): array => [str_replace('-', '', $day) => $pick([11000.0, 10800, '950.5', null, 0])])
                ->all();
        }
        if ($maybe(10)) {
            $performance['plan_expected_return'] = 0.046;
        }

        return ['kind' => 'status', 'status' => 200, 'json' => $performance];
    }
    if ($roll <= 75) {
        return $pick([
            ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
            ['kind' => 'raw', 'status' => 200, 'body' => ''],
            ['kind' => 'raw', 'status' => 200, 'body' => '5'],
            ['kind' => 'status', 'status' => 200, 'json' => ['portfolios' => 'none']],
            ['kind' => 'status', 'status' => 200, 'json' => ['portfolios' => ['a' => ['date' => '2026-11-30', 'total_amount' => 5]]]],
            ['kind' => 'status', 'status' => 200, 'json' => ['portfolios' => 7]],
            ['kind' => 'raw', 'status' => 404, 'body' => '<html>not found</html>'],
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
    $user = User::factory()->onboarded()->create(['email' => "indexa{$number}@example.com", 'currency_code' => $pick(['EUR', 'EUR', 'USD'])]);
    if ($maybe(8)) {
        SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => 'bounce', 'suppressed_at' => now()]);
    }
    $spaceId = $user->activeSpace()->id;
    $connection = BankingConnection::factory()->indexaCapital()->create([
        'user_id' => $user->id,
        'space_id' => $spaceId,
        'api_token' => "test-indexa-token-{$number}",
        'status' => $pick([...$statuses, ...array_fill(0, 6, BankingConnectionStatus::Active), BankingConnectionStatus::Error, BankingConnectionStatus::Error]),
        'last_synced_at' => $pick([null, now()->subHours(6), now()->subDays(2), now()->subMonths(3)]),
        'rate_limited_until' => $pick([null, null, null, null, null, null, now()->subHour(), now()->addHours(2)]),
        'consecutive_sync_failures' => $pick([0, 0, 0, 1, 2, 3]),
        'error_message' => $maybe(20) ? 'Old error' : null,
    ]);

    $accountIds = [];
    $balanceIds = [];
    foreach (range(1, $pick([1, 1, 2, 3])) as $index) {
        $account = Account::factory()->create([
            'user_id' => $user->id,
            'space_id' => $spaceId,
            'bank_id' => null,
            'banking_connection_id' => $connection->id,
            'name' => "Investment Portfolio (IC-{$index})",
            'external_account_id' => $maybe(6) ? $pick([null, '']) : "IC-00{$index}",
            'currency_code' => $pick(['EUR', 'EUR', 'EUR', 'USD', 'GBP']),
        ]);
        $accountIds[] = $account->id;
        foreach ($days as $day) {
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
        $answers = $planned = array_map(fn (): array => $answer(), range(1, $pick([1, 2, 3, 4])));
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
    $scenarios[] = ['connection' => $connection->id, 'user' => $user->id, 'api_token' => "test-indexa-token-{$number}", 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode(['rates' => RATES, 'scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

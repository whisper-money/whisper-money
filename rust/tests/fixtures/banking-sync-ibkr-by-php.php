<?php

/*
 * What PHP's `SyncBankingConnectionJob` makes of random Interactive Brokers connections, for
 * `banking_sync_job_parity.rs`: a user (maybe deleted, maybe with a suppressed address) with an IB
 * connection in any status, maybe backed off or out of retries, and one to three accounts (maybe
 * unkeyed, keyed by a number, in USD, EUR or JPY) holding earlier balances. Each step is one run of
 * the job (attempt 1 or 2, full or not, any trigger) with IB answering from canned replies, or the
 * job dying outside `handle`. A run that ended the job is followed by `failed()`, as the worker does.
 *
 * Recorded per step: how the run ended, what it sent to IB (method and URL, which carries the token
 * and the query), and afterwards the connection, its sync logs, the accounts' balances with their
 * invested amounts, the mails queued.
 *
 * IB answers `SendRequest` with a reference code (maybe empty) or a Flex error (bad token, deleted
 * query, throttling, still generating, others, with codes and messages missing), and `GetStatement`
 * with statements (the connection's accounts and strangers, daily rows in either date format or
 * none, totals as numbers, text or missing, positions with or without a rate), "still generating"
 * (polled again, `Sleep` faked), or Flex errors. Either may also answer 401, 403, 429, 5xx, time
 * out, or send something that isn't XML.
 *
 * No provider is reached: every outbound request is answered by the fake, one past the replies
 * with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-ibkr-by-php.php \
 *         > rust/tests/fixtures/banking-sync-ibkr-by-php.json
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

mt_srand(20261225);
Carbon::setTestNow('2026-12-01 10:20:00');
config(['cache.default' => 'array']);
Mail::fake();
Queue::fake();
Sleep::fake();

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

$days = ['2026-11-20', '2026-11-25', '2026-11-28', '2026-11-29', '2026-11-30', '2026-12-01', '2025-06-30'];

/** A Flex error reply: the code and the message each maybe missing. */
$flexError = function (string $code, string $message) use ($maybe): string {
    $code = $maybe(90) ? "<ErrorCode>{$code}</ErrorCode>" : '';
    $message = $maybe(92) ? "<ErrorMessage>{$message}</ErrorMessage>" : '';

    return "<FlexStatementResponse timestamp=\"20261201;102000\"><Status>Fail</Status>{$code}{$message}</FlexStatementResponse>";
};

$errors = [
    ['1015', 'Invalid token has been provided.'],
    ['1012', 'Token has expired.'],
    ['1018', 'Too many requests have been made from this token. Please try again shortly.'],
    ['1020', 'Invalid request or unable to validate request.'],
    ['1003', 'Statement is not available.'],
    ['1001', 'Statement could not be generated at this time. Please try again shortly.'],
    ['1004', 'Statement is incomplete at this time. Please try again shortly.'],
    ['1009', 'The server is under heavy load. Statement could not be generated at this time.'],
    ['', ''],
    ['1099', '0'],
    ['1018', '0'],
    ['1015', '0'],
];
$generating = [
    ['1019', 'Statement generation in progress. Please try again shortly.'],
    ['1005', 'Statement is not ready.'],
    ['1006', 'Something IB says.'],
    ['1050', 'Your statement is In Progress'],
];

/** A daily NAV row: dates in either format (or one IB doesn't use), totals in any shape. */
$navRow = function () use ($pick, $maybe, $days): string {
    $day = $pick($days);
    $date = $pick([$day, $day, str_replace('-', '', $day), " {$day} ", str_replace('-', '/', $day), '']);
    $total = $maybe(90) ? ' total="'.$pick(['15234.56', '10000', '0', '-50.5', '1.5e3', ' 12.5', 'abc', '', '9876.543']).'"' : '';
    $cash = $maybe(80) ? ' cash="'.$pick(['500', '0', '-20.25', '', '12x']).'"' : '';

    return "<EquitySummaryByReportDateInBase reportDate=\"{$date}\"{$cash}{$total} />";
};

$position = function () use ($pick, $maybe): string {
    $rate = $maybe(80) ? ' fxRateToBase="'.$pick(['1', '0.72', '1.08', '', '0']).'"' : '';

    return '<OpenPosition costBasisMoney="'.$pick(['8000', '1000.5', '', '-30', 'n/a']).'"'.$rate.' />';
};

/** A statement listing some of `$ids` (and maybe a stranger or an unnamed account). */
$statement = function (array $ids) use ($pick, $maybe, $navRow, $position): string {
    $xml = '';
    $listed = array_merge(array_filter($ids, fn (): bool => $maybe(80)), $maybe(15) ? [$pick(['U9999999', '', '777'])] : []);
    foreach ($listed as $id) {
        $information = $maybe(90) ? '<AccountInformation accountId="'.$id.'"'.($maybe(85) ? ' currency="'.$pick(['USD', 'EUR', 'CHF', '']).'"' : '').' />' : '';
        $rows = $maybe(92) ? '<EquitySummaryInBase>'.implode('', array_map(fn () => $navRow(), range(1, $pick([0, 1, 2, 3, 5])))).'</EquitySummaryInBase>' : '';
        $positions = $maybe(50) ? '<OpenPositions>'.implode('', array_map(fn () => $position(), range(1, $pick([1, 2, 3])))).'</OpenPositions>' : '';
        $xml .= "<FlexStatement accountId=\"{$id}\" fromDate=\"20261101\" toDate=\"20261201\">{$information}{$rows}{$positions}</FlexStatement>";
    }
    $statements = $maybe(95) ? "<FlexStatements count=\"1\">{$xml}</FlexStatements>" : '';

    return "<FlexQueryResponse queryName=\"Whisper\" type=\"AF\">{$statements}</FlexQueryResponse>";
};

/** What IB may send instead of XML, or instead of a 200. */
$broken = fn () => $pick([
    ['kind' => 'raw', 'status' => 200, 'body' => ''],
    ['kind' => 'raw', 'status' => 200, 'body' => '<html><body>Maintenance'],
    ['kind' => 'raw', 'status' => 200, 'body' => '{"status":"ok"}'],
    ['kind' => 'raw', 'status' => 200, 'body' => 'plain text'],
    ['kind' => 'raw', 'status' => 401, 'body' => 'Unauthorized'],
    ['kind' => 'raw', 'status' => 403, 'body' => '<html>Forbidden</html>'],
    ['kind' => 'raw', 'status' => 429, 'body' => 'Too Many Requests'],
    ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'slow down'], 'headers' => ['Retry-After' => '90']],
    ['kind' => 'raw', 'status' => 500, 'body' => 'Internal Server Error'],
    ['kind' => 'raw', 'status' => 503, 'body' => 'Service Unavailable'],
    ['kind' => 'timeout'],
]);

/** IB's replies for one run: `SendRequest`'s, then `GetStatement`'s polls. */
$answersFor = function (array $ids) use ($pick, $maybe, $flexError, $errors, $generating, $statement, $broken): array {
    $roll = mt_rand(1, 100);
    $send = match (true) {
        $roll <= 70 => ['kind' => 'raw', 'status' => 200, 'body' => '<FlexStatementResponse timestamp="20261201;102000"><Status>Success</Status><ReferenceCode>'.($maybe(90) ? '1234567890' : '').'</ReferenceCode></FlexStatementResponse>'],
        $roll <= 85 => ['kind' => 'raw', 'status' => 200, 'body' => $flexError(...$pick([...$errors, ...$generating]))],
        default => $broken(),
    };
    $answers = [$send];
    foreach (range(1, $pick([1, 1, 1, 2, 3, 6])) as $poll) {
        $roll = mt_rand(1, 100);
        $answers[] = match (true) {
            $roll <= 60 => ['kind' => 'raw', 'status' => 200, 'body' => $statement($ids)],
            $roll <= 80 => ['kind' => 'raw', 'status' => 200, 'body' => $flexError(...$pick($generating))],
            $roll <= 90 => ['kind' => 'raw', 'status' => 200, 'body' => $flexError(...$pick($errors))],
            default => $broken(),
        };
    }

    return $answers;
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
    $user = User::factory()->onboarded()->create(['email' => "ibkr{$number}@example.com"]);
    if ($maybe(8)) {
        SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => 'bounce', 'suppressed_at' => now()]);
    }
    $spaceId = $user->activeSpace()->id;
    $token = $pick(["test-flex-token-{$number}", "test-flex-token-{$number}", "flex token+/{$number}~ü"]);
    $queryId = $pick(['123456', '987654', 'q id&=1']);
    $connection = BankingConnection::factory()->interactiveBrokers()->create([
        'user_id' => $user->id,
        'space_id' => $spaceId,
        'api_token' => $token,
        'api_secret' => $queryId,
        'status' => $pick([...$statuses, ...array_fill(0, 6, BankingConnectionStatus::Active), BankingConnectionStatus::Error, BankingConnectionStatus::Error]),
        'last_synced_at' => $pick([null, now()->subHours(6), now()->subDays(2), now()->subMonths(3)]),
        'rate_limited_until' => $pick([null, null, null, null, null, null, now()->subHour(), now()->addHours(2)]),
        'consecutive_sync_failures' => $pick([0, 0, 0, 1, 2, 3]),
        'error_message' => $maybe(20) ? 'Old error' : null,
    ]);

    $accountIds = [];
    $balanceIds = [];
    $externalIds = [];
    foreach (range(1, $pick([1, 1, 2, 3])) as $index) {
        $account = Account::factory()->create([
            'user_id' => $user->id,
            'space_id' => $spaceId,
            'bank_id' => null,
            'banking_connection_id' => $connection->id,
            'name' => "Interactive Brokers (U{$index})",
            'external_account_id' => $externalId = $maybe(8) ? $pick([null, '', '0']) : $pick(["U100000{$index}", "U100000{$index}", "12345{$index}"]),
            'currency_code' => $pick(['USD', 'USD', 'EUR', 'JPY']),
        ]);
        $accountIds[] = $account->id;
        $externalIds[] = $externalId;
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
        $answers = $planned = $answersFor(array_values(array_filter($externalIds, fn (?string $id): bool => (bool) $id)));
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
    $scenarios[] = ['connection' => $connection->id, 'user' => $user->id, 'api_token' => $token, 'api_secret' => $queryId, 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode(['scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

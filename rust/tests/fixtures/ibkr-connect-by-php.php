<?php

/*
 * What PHP's `InteractiveBrokersController::store` makes of random users, for
 * `api_key_connect_parity.rs`: users onboarded or not, on a plan or not (with subscriptions on and
 * off), maybe with the public Interactive Brokers bank already there, post
 * `/open-banking/interactive-brokers/connect` with Flex credentials that are fine, padded, too
 * short, not strings, blank or missing, through the HTTP kernel. IB answers from canned replies, as
 * `banking-sync-ibkr-by-php.php` makes them: a reference code or a Flex error, then statements
 * (empty ones included), "still generating" (polled again, `Sleep` faked), Flex errors, failed
 * statuses, timeouts and replies that aren't XML.
 *
 * Recorded per step: the response (status and JSON), what was sent to IB (method and URL, which
 * carries the token and the query), the user's connections (credentials decrypted) and accounts,
 * the public banks, and the sync jobs queued. No provider is reached: every outbound request is
 * answered by the fake, one past the replies with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ibkr-connect-by-php.php \
 *         > rust/tests/fixtures/ibkr-connect-by-php.json
 */

use App\Jobs\SyncBankingConnectionJob;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Sleep;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261226);
Carbon::setTestNow('2026-12-01 10:00:00');
Queue::fake();
Sleep::fake();
config(['app.debug' => false, 'cache.default' => 'array']);

/** IB's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to IB. */
$sent = [];
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent) {
    $sent[] = ['method' => $request->method(), 'url' => $request->url()];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status']),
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
        $roll <= 75 => ['kind' => 'raw', 'status' => 200, 'body' => '<FlexStatementResponse timestamp="20261201;102000"><Status>Success</Status><ReferenceCode>'.($maybe(90) ? '1234567890' : '').'</ReferenceCode></FlexStatementResponse>'],
        $roll <= 88 => ['kind' => 'raw', 'status' => 200, 'body' => $flexError(...$pick([...$errors, ...$generating]))],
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

$kernel = app(Kernel::class);
/** One call through the HTTP kernel as `$user`: what the browser would see of it. */
$call = function (User $user, array $body) use ($kernel): array {
    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser($user);
    app('auth')->shouldUse('web');
    $request = Request::create('/open-banking/interactive-brokers/connect', 'POST', [], [], [], [
        'CONTENT_TYPE' => 'application/json',
        'HTTP_ACCEPT' => 'application/json',
    ], json_encode($body));
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);
    $seen = ['status' => $response->getStatusCode()];
    if ($response->getStatusCode() < 500) {
        $seen['json'] = json_decode((string) $response->getContent(), true);
    }

    return $seen;
};

/** The user's connections and accounts and the public banks, new rows by label. */
$effects = function (User $user, array &$labels): array {
    $label = function (string $id) use (&$labels): string {
        return $labels[$id] ??= 'new-connection-'.count($labels);
    };
    $connections = BankingConnection::withTrashed()->where('user_id', $user->id)->orderBy('created_at')->orderBy('id')->get()->map(fn (BankingConnection $connection): array => [
        'id' => $label($connection->id),
        'provider' => $connection->provider->value,
        'api_token' => $connection->api_token,
        'api_secret' => $connection->api_secret,
        'aspsp' => [$connection->aspsp_name, $connection->aspsp_country, $connection->aspsp_logo],
        'status' => $connection->status->value,
        'pending_accounts_data' => $connection->pending_accounts_data,
    ])->sortBy('id')->values()->all();
    $banks = DB::table('banks')->pluck('name', 'id');
    $accounts = DB::table('accounts')->where('user_id', $user->id)->get()->map(fn (object $row): array => [
        'banking_connection_id' => $row->banking_connection_id === null ? null : $label($row->banking_connection_id),
        'external_account_id' => $row->external_account_id,
        'name' => $row->name,
        'type' => $row->type,
        'currency_code' => $row->currency_code,
        'bank' => $row->bank_id === null ? null : ($banks[$row->bank_id] ?? 'missing'),
    ])->sortBy(fn (array $account): string => json_encode($account))->values()->all();

    return [
        'connections' => $connections,
        'accounts' => $accounts,
        'banks' => DB::table('banks')->whereNull('user_id')->orderBy('name')->get(['name', 'logo'])->map(fn (object $row): array => (array) $row)->all(),
    ];
};

$groups = [
    ['subscriptions' => false, 'users' => 150],
    ['subscriptions' => true, 'users' => 60],
];
$fixture = ['groups' => []];
foreach ($groups as $group) {
    config(['subscriptions.enabled' => $group['subscriptions']]);
    $scenarios = [];

    for ($index = 0; $index < $group['users']; $index++) {
        DB::beginTransaction();
        DB::table('banks')->delete();
        $user = User::factory()->create(['onboarded_at' => $maybe(65) ? now() : null]);
        $spaceId = $user->activeSpace()->id;
        if ($maybe(50)) {
            $user->subscriptions()->create([
                'type' => 'default',
                'stripe_id' => 'sub_'.Str::random(10),
                'stripe_status' => $pick(['active', 'active', 'past_due', 'canceled']),
                'stripe_price' => 'price_test',
            ]);
        }
        $bankIds = [];
        if ($maybe(30)) {
            $bankIds[] = Bank::factory()->create(['user_id' => null, 'name' => 'Interactive Brokers', 'logo' => $maybe(50) ? null : 'https://cdn.example.com/ib.png'])->id;
        }
        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'id', [$spaceId]),
            $insert('space_user', 'user_id', [$user->id]),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('banks', 'id', $bankIds),
        ]));

        $labels = [];
        $steps = [];
        foreach (range(1, $pick([1, 1, 2, 3])) as $count) {
            Cache::flush();
            $sent = [];
            $pushedBefore = count(Queue::pushed(SyncBankingConnectionJob::class));
            $body = match (true) {
                $maybe(70) => [
                    'token' => $pick(['flex-token-'.mt_rand(100000, 999999), '  flex-token-padded  ', 'flex token+/~ü-1']),
                    'query_id' => $pick(['123456', ' 987654 ', 'q id&=1']),
                ],
                $maybe(85) => $pick([
                    ['token' => 'short', 'query_id' => '123456'],
                    ['token' => 'flex-token-123456', 'query_id' => '12'],
                    ['token' => '', 'query_id' => ''],
                    ['token' => '   ', 'query_id' => '123456'],
                    ['token' => 12345678901, 'query_id' => 123456],
                    ['token' => true, 'query_id' => ['x']],
                    ['token' => array_fill(0, 11, 'x'), 'query_id' => '123456'],
                    ['token' => null, 'query_id' => null],
                ]),
                default => $pick([[], ['token' => 'flex-token-123456'], ['query_id' => '123456'], ['api_token' => 'flex-token-123456']]),
            };
            $answers = $planned = $answersFor($pick([['U1000001'], ['U1000001', '123451'], ['U1000001', 'U1000002', 'U1000003']]));
            $response = $call($user, $body);
            if (is_string($response['json']['connection_id'] ?? null)) {
                $response['json']['connection_id'] = $labels[$response['json']['connection_id']] ??= 'new-connection-'.count($labels);
            }
            if (is_string($response['json']['redirect_url'] ?? null)) {
                $response['json']['redirect_url'] = strtr($response['json']['redirect_url'], $labels);
            }
            $effectsAfter = $effects($user, $labels);
            $steps[] = [
                'body' => $body,
                'answers' => $planned,
                'response' => $response,
                'sent' => $sent,
                'jobs' => array_map(fn (SyncBankingConnectionJob $job): array => [
                    $labels[$job->bankingConnection->id] ?? 'unknown',
                    $job->trigger->value,
                    $job->fullSync,
                ], array_slice(Queue::pushed(SyncBankingConnectionJob::class)->all(), $pushedBefore)),
                'effects' => $effectsAfter,
            ];
        }

        $scenarios[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }

    $fixture['groups'][] = ['subscriptions' => $group['subscriptions'], 'scenarios' => $scenarios];
}

$fixture['route'] = '/open-banking/interactive-brokers/connect';
echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

<?php

/*
 * What PHP's `BitpandaController::store` makes of random users, for `api_key_connect_parity.rs`:
 * users onboarded or not, in any currency, on a plan or not (with subscriptions on and off), maybe
 * with the public Bitpanda bank already there, post `/open-banking/bitpanda/connect` with an API key
 * that is fine, too short, not a string, blank or missing, and a country that is fine, too long,
 * not a string or missing, through the HTTP kernel. Bitpanda answers the crypto wallets from canned
 * replies: wallets, errors (401, 403, 429, retried after a backoff `Sleep::fake()` skips, 5xx),
 * timeouts, and payloads it shouldn't send (not JSON, a scalar).
 *
 * Recorded per step: the response (status and JSON), what was sent to Bitpanda (method, URL, key),
 * the user's connections (credentials decrypted) and accounts, the public banks, and the sync jobs
 * queued. No provider is reached: every outbound request is answered by the fake, one past the
 * replies with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/bitpanda-connect-by-php.php \
 *         > rust/tests/fixtures/bitpanda-connect-by-php.json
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

mt_srand(20261229);
Carbon::setTestNow('2026-12-01 10:00:00');
Queue::fake();
Sleep::fake();
config(['app.debug' => false, 'cache.default' => 'array']);

/** Bitpanda's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to Bitpanda. */
$sent = [];
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent) {
    $sent[] = ['method' => $request->method(), 'url' => $request->url(), 'x-api-key' => $request->header('X-Api-Key')[0] ?? null];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status']),
    };
});

$failure = fn () => $pick([
    ['kind' => 'status', 'status' => 401, 'json' => ['errors' => [['status' => 401, 'title' => 'Unauthorized']]]],
    ['kind' => 'status', 'status' => 403, 'json' => ['message' => 'Forbidden']],
    ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
    ['kind' => 'status', 'status' => 500, 'json' => ['message' => 'Internal error']],
    ['kind' => 'status', 'status' => 503, 'json' => []],
    ['kind' => 'timeout'],
    ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
    ['kind' => 'raw', 'status' => 200, 'body' => '5'],
]);

/** Bitpanda's replies to the wallets request: 429s retried until one gets through, or not. */
$walletAnswers = function () use ($pick, $maybe, $failure): array {
    $answers = $maybe(15) ? array_fill(0, $pick([1, 2, 4]), ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']]) : [];
    $answers[] = $maybe(20) ? $failure() : ['kind' => 'status', 'status' => 200, 'json' => $pick([
        ['data' => [['type' => 'wallet', 'id' => 'w-1', 'attributes' => ['cryptocoin_symbol' => 'BTC', 'balance' => '0.5', 'deleted' => false]]]],
        ['data' => []],
        ['meta' => []],
    ])];

    return $answers;
};

$kernel = app(Kernel::class);
/** One call through the HTTP kernel as `$user`: what the browser would see of it. */
$call = function (User $user, array $body) use ($kernel): array {
    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser($user);
    app('auth')->shouldUse('web');
    $request = Request::create('/open-banking/bitpanda/connect', 'POST', [], [], [], [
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
        $user = User::factory()->create(['onboarded_at' => $maybe(65) ? now() : null, 'currency_code' => $pick(['EUR', 'EUR', 'USD', 'GBP'])]);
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
            $bankIds[] = Bank::factory()->create(['user_id' => null, 'name' => 'Bitpanda', 'logo' => $maybe(50) ? null : 'https://cdn.example.com/bitpanda.png'])->id;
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
            $body = array_filter([
                'api_key' => match (true) {
                    $maybe(65) => $pick(['bitpanda-key-'.mt_rand(100000, 999999), '  bitpanda-key-padded  ']),
                    $maybe(80) => $pick(['short', '', '   ', 12345, 12345678901, true, ['x'], array_fill(0, 11, 'x'), null]),
                    default => 'absent',
                },
                'country' => match (true) {
                    $maybe(80) => $pick(['ES', 'DE', 'AT']),
                    $maybe(70) => $pick(['ESP', 'e', '', 12, ['E', 'S'], null, ' ES ']),
                    default => 'absent',
                },
            ], fn (mixed $value): bool => $value !== 'absent');
            $answers = $planned = $walletAnswers();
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

$fixture['route'] = '/open-banking/bitpanda/connect';
echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

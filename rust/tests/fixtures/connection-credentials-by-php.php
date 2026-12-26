<?php

/*
 * What PHP's `ConnectionController::updateCredentials` makes of random users, for
 * `connection_credentials_parity.rs`: users on a plan or not (with subscriptions on and off), with
 * Indexa Capital, Wise, Bitpanda, Kraken, Binance, Coinbase, Interactive Brokers and Enable Banking
 * connections in any status (some failing, backing off, deleted, or another user's), send `PATCH
 * /settings/connections/{connection}/credentials` from the connections page as a form, with
 * credentials that are fine, padded, too short, not strings, blank, missing or for another
 * provider. The provider answers the check from canned replies: accepted, refused (401, 403),
 * throttled (Bitpanda, Kraken, Binance and Coinbase retrying after a backoff `Sleep::fake()` skips), down, timing
 * out, sending what it shouldn't; Kraken also listing errors inside a 200, a missing permission
 * among them, which the user is told by name.
 *
 * Recorded per step: the response (status, and for a redirect where to and the flashed message and
 * errors), what was sent to the provider (method, URL, the header the token travels in, and for
 * Kraken the form body without its nonce and whether API-Sign signs it, for Binance whether the
 * query's signature signs the rest of it, whose timestamp is the wall clock's and reads `T`, for
 * Coinbase its JWT as `coinbase-keys.php` records it, in place of the Authorization header), the
 * connections afterwards (credentials decrypted) and the sync jobs queued. No provider is reached:
 * every outbound request is answered by the fake, one past the replies with a 404.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/connection-credentials-by-php.php \
 *         > rust/tests/fixtures/connection-credentials-by-php.json
 */

use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingProvider;
use App\Jobs\SyncBankingConnectionJob;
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
require __DIR__.'/coinbase-keys.php';

mt_srand(20261227);
Carbon::setTestNow('2026-12-01 10:00:00');
Queue::fake();
Sleep::fake();
config(['app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array']);

/** The provider's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to the provider. */
$sent = [];
/** The secret Kraken's and Binance's requests are signed with. */
$secret = '';
/** The key Coinbase's requests are signed with. */
$key = null;
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent, &$secret, &$key) {
    $body = $request->body();
    $signed = null;
    if ($request->hasHeader('API-Sign')) {
        parse_str($body, $fields);
        $path = parse_url($request->url(), PHP_URL_PATH);
        $signed = $request->header('API-Sign')[0] === base64_encode(hash_hmac('sha512', $path.hash('sha256', ($fields['nonce'] ?? '').$body, true), base64_decode($secret), true));
    } elseif (preg_match('/\?(.*)&signature=([0-9a-f]*)$/', $request->url(), $query)) {
        $signed = hash_hmac('sha256', $query[1], $secret) === $query[2];
    }
    $sent[] = [
        'method' => $request->method(),
        'url' => preg_replace(['/timestamp=\d+/', '/&signature=[0-9a-f]*$/'], ['timestamp=T', ''], $request->url()),
        'authorization' => str_contains($request->url(), 'api.coinbase.com') ? null : ($request->header('Authorization')[0] ?? null),
        'jwt' => str_contains($request->url(), 'api.coinbase.com') ? jwtOf($request, $key) : null,
        'x-auth-token' => $request->header('X-AUTH-TOKEN')[0] ?? null,
        'x-api-key' => $request->header('X-Api-Key')[0] ?? null,
        'api-key' => $request->header('API-Key')[0] ?? null,
        'x-mbx-apikey' => $request->header('X-MBX-APIKEY')[0] ?? null,
        'body' => preg_replace('/^nonce=\d+&?/', '', $body),
        'signed' => $signed,
    ];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status']),
    };
});

$failure = fn () => $pick([
    ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'invalid_token']],
    ['kind' => 'status', 'status' => 403, 'json' => ['message' => 'Forbidden']],
    ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
    ['kind' => 'status', 'status' => 500, 'json' => ['message' => 'Internal error']],
    ['kind' => 'status', 'status' => 503, 'json' => []],
    ['kind' => 'timeout'],
    ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
    ['kind' => 'raw', 'status' => 200, 'body' => '5'],
]);

$flexSuccess = '<FlexStatementResponse><Status>Success</Status><ReferenceCode>999</ReferenceCode></FlexStatementResponse>';
$flexStatement = '<FlexQueryResponse queryName="Whisper" type="AF"><FlexStatements count="1"><FlexStatement accountId="U1234567">'
    .'<EquitySummaryInBase><EquitySummaryByReportDateInBase reportDate="20261130" cash="0" total="100" /></EquitySummaryInBase>'
    .'</FlexStatement></FlexStatements></FlexQueryResponse>';
$flexError = fn (string $code, string $message): string => "<FlexStatementResponse><Status>Fail</Status><ErrorCode>{$code}</ErrorCode><ErrorMessage>{$message}</ErrorMessage></FlexStatementResponse>";

/** Kraken refusing a permission check, inside a 200 or not. */
$krakenFailure = fn () => $pick([
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => ['EGeneral:Permission denied']]],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => ['EAPI:Invalid key']]],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => ['EService:Unavailable']]],
    ['kind' => 'status', 'status' => 403, 'json' => ['error' => ['EGeneral:Permission denied']]],
    ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => 'x']],
    $failure(),
]);

/** The provider's replies to the check of new credentials. */
$answersFor = fn (BankingProvider $provider): array => match ($provider) {
    BankingProvider::IndexaCapital => [$maybe(60) ? ['kind' => 'status', 'status' => 200, 'json' => $pick([['accounts' => []], ['email' => 'a@example.com'], []])] : $failure()],
    BankingProvider::Wise => [$maybe(60) ? ['kind' => 'status', 'status' => 200, 'json' => $pick([[['id' => 1, 'type' => 'personal']], []])] : $failure()],
    BankingProvider::Bitpanda => [
        ...($maybe(15) ? array_fill(0, $pick([1, 4]), ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']]) : []),
        $maybe(60) ? ['kind' => 'status', 'status' => 200, 'json' => $pick([['data' => []], ['data' => [['id' => 'w-1']]]])] : $failure(),
    ],
    BankingProvider::Kraken => [
        ...($maybe(10) ? array_fill(0, $pick([1, 4]), ['kind' => 'status', 'status' => 200, 'json' => ['error' => ['EAPI:Rate limit exceeded']]]) : []),
        $maybe(75) ? ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => ['ZEUR' => '1']]] : $krakenFailure(),
        $maybe(75) ? ['kind' => 'status', 'status' => 200, 'json' => ['error' => [], 'result' => ['ledger' => [], 'count' => 0]]] : $krakenFailure(),
    ],
    BankingProvider::Binance => [
        ...($maybe(12) ? array_fill(0, $pick([1, 4]), ['kind' => 'status', 'status' => 429, 'json' => ['code' => -1003, 'msg' => 'Too many requests.']]) : []),
        $maybe(60) ? ['kind' => 'status', 'status' => 200, 'json' => $pick([['balances' => []], ['balances' => [['asset' => 'BTC', 'free' => '1', 'locked' => '0']]], []])] : $pick([
            ['kind' => 'status', 'status' => 401, 'json' => ['code' => -2015, 'msg' => 'Invalid API-key, IP, or permissions for action.']],
            ['kind' => 'status', 'status' => 400, 'json' => ['code' => -2014, 'msg' => 'API-key format invalid.']],
            ['kind' => 'status', 'status' => 418, 'json' => ['code' => -1003, 'msg' => 'Way too many requests; IP banned.']],
            ['kind' => 'raw', 'status' => 200, 'body' => 'null'],
            $failure(),
        ]),
    ],
    BankingProvider::Coinbase => [
        ...($maybe(12) ? array_fill(0, $pick([1, 4]), ['kind' => 'status', 'status' => 429, 'json' => ['error' => 'rate limit']]) : []),
        $maybe(60) ? ['kind' => 'status', 'status' => 200, 'json' => $pick([['accounts' => [], 'has_next' => false], ['accounts' => [['currency' => 'BTC']]], []])] : $pick([
            ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'unauthorized']],
            ['kind' => 'status', 'status' => 400, 'json' => ['error' => 'INVALID_ARGUMENT']],
            ['kind' => 'raw', 'status' => 200, 'body' => 'null'],
            $failure(),
        ]),
    ],
    BankingProvider::InteractiveBrokers => $pick([
        [['kind' => 'raw', 'status' => 200, 'body' => $flexSuccess], ['kind' => 'raw', 'status' => 200, 'body' => $flexStatement]],
        [['kind' => 'raw', 'status' => 200, 'body' => $flexSuccess], ['kind' => 'raw', 'status' => 200, 'body' => '<FlexQueryResponse/>']],
        [['kind' => 'raw', 'status' => 200, 'body' => $flexSuccess], ['kind' => 'raw', 'status' => 200, 'body' => $flexError('1019', 'Statement generation in progress.')], ['kind' => 'raw', 'status' => 200, 'body' => $flexStatement]],
        [['kind' => 'raw', 'status' => 200, 'body' => $flexError('1015', 'Invalid token has been provided.')]],
        [['kind' => 'raw', 'status' => 200, 'body' => $flexError('1018', 'Too many requests.')]],
        [['kind' => 'raw', 'status' => 200, 'body' => 'not xml']],
        [$failure()],
    ]),
    default => [],
};

/** A body for the provider's credentials, or for another's, in any shape. */
$bodyFor = fn (BankingProvider $provider, array $key): array => match (true) {
    $maybe(15) => $pick([[], ['api_token' => 'some-token-value-12345'], ['token' => 'flex-token-123456', 'query_id' => '123456'], ['api_key' => 'valid-key-12345678']]),
    $provider === BankingProvider::InteractiveBrokers && $maybe(70) => ['token' => 'flex-token-'.mt_rand(100000, 999999), 'query_id' => $pick(['123456', ' 987654 ', 'q id&=1'])],
    $provider === BankingProvider::InteractiveBrokers => $pick([
        ['token' => 'flex-token-'.mt_rand(100000, 999999), 'query_id' => $pick(['123456', ' 987654 ', 'q id&=1'])],
        ['token' => '  flex token+/~ü-1  ', 'query_id' => '123456'],
        ['token' => 'short', 'query_id' => '12'],
        ['token' => 12345678901, 'query_id' => ['x']],
        ['token' => '', 'query_id' => null],
    ]),
    $provider === BankingProvider::Binance => [
        'api_key' => $maybe(85) ? $pick(['new-binance-key-'.mt_rand(100000, 999999), '  padded-key-12345  ']) : $pick(['short', '', 12345678901, null]),
        'api_secret' => $maybe(85) ? $pick(['new-binance-secret-'.mt_rand(100000, 999999), '  padded secret ü+&=  ']) : $pick(['short', '', ['x']]),
    ],
    $provider === BankingProvider::Coinbase => [
        'api_key_name' => $maybe(85) ? $pick([$key['name'], "  {$key['name']}  "]) : $pick(['not-a-valid-format', '', 12345678901, null]),
        'private_key' => $maybe(85) ? $key['secret'] : $pick(['short', '', ['x']]),
    ],
    $provider === BankingProvider::Kraken => [
        'api_key' => $maybe(85) ? $pick(['new-kraken-key-'.mt_rand(100000, 999999), '  padded-key-12345  ']) : $pick(['short', '', 12345678901, null]),
        'api_secret' => $maybe(85) ? $pick([base64_encode('new-secret-'.mt_rand(100000, 999999)), '  '.base64_encode('padded-secret').'  ', 'not base64! secret']) : $pick(['short', '', ['x']]),
    ],
    $provider === BankingProvider::Bitpanda => ['api_key' => $pick(['new-key-'.mt_rand(100000, 999999), '  padded-key-12345  ', 'short', '', 12345678901, ['x'], null])],
    default => ['api_token' => $pick(['new-token-'.mt_rand(100000, 999999), '  padded-token-12345  ', 'short', '', '   ', 12345678901, true, ['x'], array_fill(0, 11, 'x'), null])],
};

$kernel = app(Kernel::class);
/** One form submission through the HTTP kernel as `$user`, from the connections page. */
$call = function (User $user, string $uri, array $body) use ($kernel): array {
    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser($user);
    app('auth')->shouldUse('web');
    app('session')->driver()->flush();
    $request = Request::create($uri, 'PATCH', [], [], [], [
        'CONTENT_TYPE' => 'application/json',
        'HTTP_ACCEPT' => 'text/html',
        'HTTP_REFERER' => 'http://localhost/settings/connections',
    ], json_encode($body));
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);
    $seen = ['status' => $response->getStatusCode()];
    if ($response->isRedirect()) {
        $session = $request->hasSession() ? $request->session() : null;
        $seen['location'] = $response->headers->get('Location');
        $seen['flash'] = $session?->get('success');
        $seen['errors'] = $session?->get('errors')?->getBag('default')->toArray() ?? [];
    }

    return $seen;
};

/** The connections of the step's users, credentials decrypted. */
$effects = fn (array $connectionIds): array => BankingConnection::withTrashed()->whereIn('id', $connectionIds)->orderBy('id')->get()
    ->map(fn (BankingConnection $connection): array => [
        'id' => $connection->id,
        'api_token' => $connection->api_token,
        'api_secret' => $connection->api_secret,
        'status' => $connection->status->value,
        'error_message' => $connection->error_message,
        'consecutive_sync_failures' => (int) $connection->consecutive_sync_failures,
        'broken_at' => $connection->broken_at?->toDateTimeString(),
        'action_required_reason' => $connection->action_required_reason,
        'ledger_synced_until' => $connection->ledger_synced_until?->format('Y-m-d H:i:s'),
    ])->all();

$providers = [BankingProvider::IndexaCapital, BankingProvider::Wise, BankingProvider::Bitpanda, BankingProvider::Kraken, BankingProvider::Kraken, BankingProvider::Binance, BankingProvider::Binance, BankingProvider::Coinbase, BankingProvider::Coinbase, BankingProvider::InteractiveBrokers, BankingProvider::InteractiveBrokers, BankingProvider::InteractiveBrokers, BankingProvider::IndexaCapital, BankingProvider::Wise, BankingProvider::EnableBanking];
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
        $user = User::factory()->onboarded()->create();
        $other = User::factory()->onboarded()->create();
        if ($maybe(50)) {
            $user->subscriptions()->create([
                'type' => 'default',
                'stripe_id' => 'sub_'.Str::random(10),
                'stripe_status' => $pick(['active', 'active', 'past_due', 'canceled']),
                'stripe_price' => 'price_test',
            ]);
        }
        $connections = [];
        $credentials = [];
        foreach (range(1, $pick([1, 2, 3])) as $count) {
            $provider = $pick($providers);
            $owner = $maybe(12) ? $other : $user;
            $token = $provider === BankingProvider::EnableBanking ? null : "old-token-{$index}-{$count}";
            $secret = match ($provider) {
                BankingProvider::InteractiveBrokers => "old-query-{$count}",
                BankingProvider::Kraken => base64_encode("old-secret-{$count}"),
                BankingProvider::Binance => "old-binance-secret-{$count}",
                BankingProvider::Coinbase => "old-coinbase-private-key-{$count}",
                default => null,
            };
            $connection = BankingConnection::factory()->create([
                'user_id' => $owner->id,
                'space_id' => $owner->activeSpace()->id,
                'provider' => $provider,
                'api_token' => $token,
                'api_secret' => $secret,
                'status' => $pick([...BankingConnectionStatus::cases(), BankingConnectionStatus::Error, BankingConnectionStatus::Error, BankingConnectionStatus::Active]),
                'error_message' => $maybe(50) ? 'Authentication failed.' : null,
                'consecutive_sync_failures' => $pick([0, 1, 3, 4]),
                'broken_at' => $maybe(40) ? now()->subDays(2) : null,
                'action_required_reason' => $maybe(40) ? $pick(BankingConnectionActionReason::cases()) : null,
                'ledger_synced_until' => $maybe(40) ? now()->subDays(3) : null,
            ]);
            if ($maybe(6)) {
                $connection->delete();
            }
            $connections[] = $connection;
            $credentials[$connection->id] = ['api_token' => $token, 'api_secret' => $secret];
        }
        $ids = array_map(fn (BankingConnection $connection): string => $connection->id, $connections);
        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id, $other->id]),
            $insert('spaces', 'id', [$user->activeSpace()->id, $other->activeSpace()->id]),
            $insert('space_user', 'user_id', [$user->id, $other->id]),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('banking_connections', 'id', $ids),
        ]));

        $steps = [];
        foreach (range(1, $pick([1, 1, 2, 3])) as $count) {
            Cache::flush();
            $sent = [];
            $pushedBefore = count(Queue::pushed(SyncBankingConnectionJob::class));
            $target = $pick($connections);
            $key = coinbaseKey($pick, $index * 10 + $count);
            $body = $bodyFor($target->provider, $key);
            $secret = is_string($body['api_secret'] ?? null) ? trim($body['api_secret']) : '';
            $answers = $planned = $answersFor($target->provider);
            $response = $call($user, "/settings/connections/{$target->id}/credentials", $body);
            $steps[] = [
                'connection' => $target->id,
                'body' => $body,
                'public_key' => $key['public'],
                'answers' => $planned,
                'response' => $response,
                'sent' => $sent,
                'jobs' => array_map(fn (SyncBankingConnectionJob $job): array => [
                    $job->bankingConnection->id,
                    $job->trigger->value,
                    $job->fullSync,
                ], array_slice(Queue::pushed(SyncBankingConnectionJob::class)->all(), $pushedBefore)),
                'effects' => $effects($ids),
            ];
        }

        // The rows carry the credentials encrypted with this run's APP_KEY: the replay encrypts them again with its own.
        $scenarios[] = ['user' => $user->id, 'sql' => $sql, 'credentials' => $credentials, 'steps' => $steps];
        DB::rollBack();
    }

    $fixture['groups'][] = ['subscriptions' => $group['subscriptions'], 'scenarios' => $scenarios];
}

echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

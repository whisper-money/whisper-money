<?php

/*
 * What PHP's Enable Banking authorization flow makes of random users, for
 * `open_banking_authorization_parity.rs`: the bank picker, starting, renewing and reconnecting an
 * authorization and the bank's callback, called through the HTTP kernel in random sequences with
 * Enable Banking answering from canned replies. Recorded per step: the response (status, JSON,
 * redirect and flash, or the page), what was sent to the provider (method, URL, body, the JWT's
 * header and claims but its timestamps), the rows it left and the sync jobs it queued.
 *
 * No provider is reached: every outbound request is answered by the fake, and a stray one fails.
 * Each user, onboarded or not, on a plan or not, has connections in every status (some deleted, some
 * mid-authorization with a state token) to one of a few banks, accounts linked to them by uid and
 * IBAN, and maybe someone else's connection. The provider answers well, with errors (400 ASPSP,
 * 401, 403, 422, 429, 5xx), by timing out, or with payloads it shouldn't send (not JSON, wrong
 * shapes, accounts without uids, duplicated IBANs).
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/open-banking-authorization-by-php.php \
 *         > rust/tests/fixtures/open-banking-authorization-by-php.json
 */

use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingProvider;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\Account;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Foundation\Testing\Concerns\InteractsWithContainer;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261218);
Carbon::setTestNow('2026-12-01 10:00:00');
Queue::fake();
// The pages render without a frontend build.
$withoutVite = new class
{
    use InteractsWithContainer {
        withoutVite as public;
    }

    public $app;
};
$withoutVite->app = app();
$withoutVite->withoutVite();

$key = openssl_pkey_new(['private_key_bits' => 2048, 'private_key_type' => OPENSSL_KEYTYPE_RSA]);
openssl_pkey_export($key, $pem);
$keyPath = 'storage/framework/enable-banking-'.getmypid().'.pem';
file_put_contents(base_path($keyPath), $pem);
config([
    'app.debug' => false,
    'cache.default' => 'array',
    'services.enablebanking.enabled' => true,
    'services.enablebanking.app_id' => 'test-app-id',
    'services.enablebanking.private_key_path' => $keyPath,
    'services.enablebanking.redirect_url' => 'https://example.com/callback',
]);

$banks = [['Test Bank', 'ES'], ['Banco Uno', 'ES'], ['Caixa Geral', 'PT']];

/** The provider's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to the provider. */
$sent = [];
/** The scenario's own state tokens: any other one sent is the flow's random one, named by length. */
$knownTokens = [];
// The shared scenarios fake every request with a 404 first: start over with these replies only.
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent, &$knownTokens) {
    $token = Str::after($request->header('Authorization')[0] ?? '', 'Bearer ');
    [$header, $claims] = array_map(
        fn (string $part): mixed => json_decode(base64_decode(strtr($part, '-_', '+/')), true),
        array_slice(explode('.', $token.'..'), 0, 2),
    );
    $lifetime = is_array($claims) ? ($claims['exp'] ?? 0) - ($claims['iat'] ?? 0) : null;
    unset($claims['iat'], $claims['exp']);
    $body = $request->method() === 'GET' ? null : json_decode($request->body(), true);
    if (is_string($body['state'] ?? null) && ! in_array($body['state'], $knownTokens, true)) {
        $body['state'] = 'random:'.strlen($body['state']);
    }
    $sent[] = [
        'method' => $request->method(),
        'url' => $request->url(),
        'body' => $body,
        'accept' => $request->header('Accept')[0] ?? null,
        'jwt' => ['header' => $header, 'claims' => $claims, 'lifetime' => $lifetime],
    ];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status']),
    };
});

/** An account as a session lists it: uid, IBAN, names and currency, each maybe missing. */
$sessionAccount = function (array $ibans) use ($pick, $maybe): array {
    $account = [];
    if ($maybe(92)) {
        $account['uid'] = $pick(['uid-a', 'uid-b', 'uid-c', 'uid-d', 'uid-e']).($maybe(30) ? '-'.mt_rand(1, 9) : '');
    }
    if ($maybe(80)) {
        $account['account_id'] = ['iban' => $maybe(70) ? $pick($ibans) : 'ES'.mt_rand(1000, 9999)];
    }
    if ($maybe(60)) {
        $account['name'] = $pick(['MAIN ACCOUNT', 'cuenta nómina', 'Ahorro', '', 'JOINT  account']);
    }
    if ($maybe(50)) {
        $account['product'] = $pick(['CUENTA ONLINE', 'Savings', 'cuenta corriente']);
    }
    if ($maybe(85)) {
        $account['currency'] = $pick(['EUR', 'eur', 'USD', 'GBP', 'XXX', '']);
    }

    return $account;
};

/** A reply of the provider to `$op`: what it should answer, an error, a timeout, or nonsense. */
$answer = function (string $op, array $banks, array $ibans) use ($pick, $maybe, $sessionAccount): array {
    if ($maybe(35)) {
        return $pick([
            ['kind' => 'status', 'status' => 400, 'json' => ['error' => 'ASPSP_ERROR', 'message' => 'Error interacting with ASPSP']],
            ['kind' => 'status', 'status' => 400, 'json' => ['detail' => ['error_name' => 'AccountNotAccessibleException']]],
            ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'EXPIRED_SESSION']],
            ['kind' => 'status', 'status' => 403, 'json' => ['detail' => ['error_name' => 'PsuActionRequiredException']]],
            ['kind' => 'status', 'status' => 422, 'json' => ['message' => 'Invalid redirect URL']],
            ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
            ['kind' => 'status', 'status' => 500, 'json' => ['message' => 'Internal error']],
            ['kind' => 'status', 'status' => 502, 'json' => []],
            ['kind' => 'status', 'status' => 503, 'json' => ['message' => 'Unavailable']],
            ['kind' => 'timeout'],
            ['kind' => 'timeout'],
        ]);
    }
    if ($maybe(6)) {
        return $pick([
            ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
            ['kind' => 'raw', 'status' => 200, 'body' => ''],
            ['kind' => 'status', 'status' => 200, 'json' => []],
        ]);
    }

    return match ($op) {
        'institutions' => ['kind' => 'status', 'status' => 200, 'json' => ['aspsps' => array_map(fn (): array => array_filter([
            'name' => $pick(['DKB', 'Sparkasse', 'Test Bank', 'N26', 'ING']),
            'country' => $pick(['DE', 'ES']),
            'logo' => $maybe(70) ? 'https://cdn.example.com/'.mt_rand(1, 9).'.png' : null,
            'beta' => $maybe(50),
            'maximum_consent_validity' => $maybe(40) ? $pick([7_776_000, 15_552_000]) : null,
        ], fn (mixed $value): bool => $value !== null), range(1, mt_rand(0, 4)))]],
        'session' => (function () use ($pick, $maybe, $banks, $ibans, $sessionAccount): array {
            [$name, $country] = $maybe(85) ? $pick($banks) : ['Other Bank', 'FR'];
            $session = [
                'session_id' => 'session-'.mt_rand(1, 999),
                'aspsp' => ['name' => $name, 'country' => $country],
                'access' => ['valid_until' => $pick(['2027-03-01T10:00:00.000000+02:00', '2027-02-28T23:30:00Z', '2027-03-01'])],
                'accounts' => array_map(fn (): array => $sessionAccount($ibans), range(1, $pick([0, 1, 1, 2, 2, 3, 4]))),
            ];
            if ($maybe(5)) {
                unset($session['access']);
            }

            return ['kind' => 'status', 'status' => 200, 'json' => $session];
        })(),
        default => ['kind' => 'status', 'status' => 200, 'json' => [
            'url' => $pick(['http://bank.example.com/authorize?x=1', 'https://bank.example.com/auth', 'http://bank.example.com:8080/a']),
            'authorization_id' => 'auth-'.mt_rand(1, 999),
        ]],
    };
};

$kernel = app(Kernel::class);
/** One call through the HTTP kernel, as `$user` or nobody: what the browser would see of it. */
$call = function (?User $user, string $method, string $uri, ?array $body = null) use ($kernel): array {
    app('auth')->forgetGuards();
    if ($user !== null) {
        app('auth')->guard('web')->setUser($user);
        app('auth')->shouldUse('web');
    }
    $request = Request::create($uri, $method, [], [], [], [
        'CONTENT_TYPE' => 'application/json',
        'HTTP_ACCEPT' => 'application/json',
    ], $body === null ? null : json_encode($body));
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);
    $content = (string) $response->getContent();
    $seen = ['status' => $response->getStatusCode()];
    if ($response->isRedirect()) {
        $seen['location'] = $response->headers->get('Location');
        $session = $request->hasSession() ? $request->session() : null;
        $seen['flash'] = ['success' => $session?->get('success'), 'error' => $session?->get('error')];
    } elseif (preg_match('#<script data-page="app" type="application/json">(.*?)</script>#s', $content, $match)) {
        $page = json_decode(html_entity_decode($match[1]), true);
        $seen['page'] = ['component' => $page['component'], 'props' => array_intersect_key($page['props'], array_flip(['status', 'message', 'bank']))];
    } elseif ($response->getStatusCode() < 500) {
        $seen['json'] = json_decode($content, true);
    }

    return $seen;
};

/** The labels new rows get, in the order they appear, so both apps name them alike. */
$labels = [];
$label = function (string $id, string $prefix) use (&$labels): string {
    return $labels[$id] ??= $prefix.'-'.count(array_filter($labels, fn (string $label): bool => str_starts_with($label, $prefix.'-')));
};

/** The rows of `$users` the flow reads and writes, new ones by label. */
$effects = function (array $userIds, array $known) use ($label): array {
    $connection = fn (?string $id): ?string => $id === null ? null : (in_array($id, $known, true) ? $id : $label($id, 'new-connection'));
    $connections = DB::table('banking_connections')->whereIn('user_id', $userIds)->get()->each(fn (object $row) => $connection($row->id))->map(fn (object $row): array => [
        'id' => $connection($row->id),
        'user_id' => $row->user_id,
        'provider' => $row->provider,
        'authorization_id' => $row->authorization_id,
        'state_token' => $row->state_token === null || in_array($row->state_token, $known, true) ? $row->state_token : 'random:'.strlen($row->state_token),
        'session_id' => $row->session_id,
        'aspsp' => [$row->aspsp_name, $row->aspsp_country, $row->aspsp_logo],
        'status' => $row->status,
        'valid_until' => $row->valid_until,
        'error_message' => $row->error_message,
        'consecutive_sync_failures' => (int) $row->consecutive_sync_failures,
        'broken_at' => $row->broken_at,
        'action_required_reason' => $row->action_required_reason,
        'pending_accounts_data' => json_decode($row->pending_accounts_data ?? 'null', true),
        'deleted' => $row->deleted_at !== null,
    ])->sortBy('id')->values()->all();
    $banks = DB::table('banks')->pluck('name', 'id');
    $accounts = DB::table('accounts')->whereIn('user_id', $userIds)->get()->map(fn (object $row): array => [
        'id' => in_array($row->id, $known, true) ? $row->id : 'new:'.$row->external_account_id.':'.$row->name,
        'banking_connection_id' => $connection($row->banking_connection_id),
        'external_account_id' => $row->external_account_id,
        'name' => $row->name,
        'type' => $row->type,
        'currency_code' => $row->currency_code,
        'iban' => $row->iban,
        'bank' => $row->bank_id === null ? null : ($banks[$row->bank_id] ?? 'missing'),
    ])->sortBy('id')->values()->all();

    return ['connections' => $connections, 'accounts' => $accounts, 'banks' => DB::table('banks')->whereNull('user_id')->orderBy('name')->get(['name', 'logo'])->map(fn (object $row): array => (array) $row)->all()];
};

$groups = [
    ['subscriptions' => false, 'users' => 110],
    ['subscriptions' => true, 'users' => 40],
];
$fixture = ['groups' => []];
$scenarioNumber = 0;
foreach ($groups as $group) {
    config(['subscriptions.enabled' => $group['subscriptions']]);
    $scenarios = [];

    for ($index = 0; $index < $group['users']; $index++) {
        $scenarioNumber++;
        DB::beginTransaction();
        DB::table('banks')->delete();
        $labels = [];
        $user = User::factory()->create(['onboarded_at' => $maybe(70) ? now() : null]);
        $other = User::factory()->create(['onboarded_at' => now()]);
        $spaceId = $user->activeSpace()->id;
        if ($maybe(50)) {
            $user->subscriptions()->create([
                'type' => 'default',
                'stripe_id' => 'sub_'.Str::random(10),
                'stripe_status' => $pick(['active', 'active', 'past_due', 'canceled']),
                'stripe_price' => 'price_test',
            ]);
        }

        $ibans = array_map(fn (int $n): string => 'ES00'.$scenarioNumber.'0'.$n, range(1, 4));
        $tokens = [];
        $connectionIds = [];
        $accountIds = [];
        $bankIds = [];
        $owners = [$user, $user, $user, $maybe(40) ? $other : $user];
        foreach (range(1, mt_rand(0, 4)) as $count) {
            $owner = $pick($owners);
            [$name, $country] = $pick($banks);
            $status = $pick([...BankingConnectionStatus::cases(), BankingConnectionStatus::Active, BankingConnectionStatus::Pending]);
            $token = $maybe(55) ? "state-{$scenarioNumber}-{$count}" : null;
            $connection = BankingConnection::factory()->create([
                'user_id' => $owner->id,
                'space_id' => $owner->activeSpace()->id,
                'provider' => $maybe(92) ? BankingProvider::EnableBanking : BankingProvider::Wise,
                'aspsp_name' => $name,
                'aspsp_country' => $country,
                'aspsp_logo' => $pick([null, 'https://cdn.example.com/l.png', 'https://enablebanking.com/brands/ES/Test%20Bank/']),
                'status' => $status,
                'state_token' => $token,
                'valid_until' => $maybe(85) ? now()->addDays(mt_rand(-30, 90)) : null,
                'error_message' => $maybe(30) ? 'It broke' : null,
                'consecutive_sync_failures' => mt_rand(0, 3),
                'broken_at' => $maybe(40) ? now()->subDays(2) : null,
                'action_required_reason' => $maybe(40) ? $pick(BankingConnectionActionReason::cases()) : null,
                'pending_accounts_data' => $status === BankingConnectionStatus::AwaitingMapping ? [['uid' => 'uid-x', 'currency' => 'EUR']] : null,
                'deleted_at' => $maybe(12) ? now() : null,
            ]);
            $connectionIds[] = $connection->id;
            if ($token !== null) {
                $tokens[] = $token;
            }
            foreach (range(1, $pick([0, 0, 1, 1, 2, 3])) as $accountCount) {
                $account = Account::factory()->create([
                    'user_id' => $owner->id,
                    'space_id' => $owner->activeSpace()->id,
                    'banking_connection_id' => $connection->id,
                    'external_account_id' => $maybe(85) ? $pick(['uid-a', 'uid-b', 'old-'.mt_rand(1, 99)]) : null,
                    'iban' => $maybe(70) ? $pick($ibans) : null,
                    'created_at' => now()->subMinutes(mt_rand(1, 500)),
                ]);
                $accountIds[] = $account->id;
                $bankIds[] = $account->bank_id;
            }
        }
        if ($maybe(30)) {
            $bankIds[] = Bank::factory()->create(['user_id' => null, 'name' => $pick($banks)[0], 'logo' => $maybe(50) ? null : 'https://old/logo.png'])->id;
        }

        $known = [...$connectionIds, ...$accountIds, ...$tokens];
        $knownTokens = $tokens;
        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id, $other->id]),
            $insert('spaces', 'id', [$spaceId, $other->activeSpace()->id]),
            $insert('space_user', 'user_id', [$user->id, $other->id]),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('banks', 'id', array_values(array_filter($bankIds))),
            $insert('banking_connections', 'id', $connectionIds),
            $insert('accounts', 'id', $accountIds),
        ]));

        $steps = [];
        foreach (range(1, mt_rand(2, 6)) as $count) {
            Cache::flush();
            $sent = [];
            $pushedBefore = count(Queue::pushed(SyncBankingConnectionJob::class));
            $op = $pick(['institutions', 'authorize', 'authorize', 'reauthorize', 'reconnect', 'callback', 'callback', 'callback', 'callback']);
            $signedIn = $op !== 'callback' || $maybe(80) ? $user : null;
            $target = fn (): string => $connectionIds !== [] && $maybe(90) ? $pick($connectionIds) : $pick([(string) Str::uuid(), 'not-a-uuid']);
            $answers = $planned = [$answer($op === 'callback' ? 'session' : ($op === 'institutions' ? 'institutions' : 'auth'), $banks, $ibans), $answer('auth', $banks, $ibans)];
            [$method, $uri, $body] = match ($op) {
                'institutions' => ['GET', '/open-banking/institutions'.$pick(['?country=ES', '?country=DE', '?country=es', '?country=ESP', '?country=', '', '?country[]=ES']), null],
                'authorize' => ['POST', '/open-banking/authorize', $maybe(85) ? array_filter([
                    'aspsp_name' => $maybe(10) ? $pick(['', '  ', 5]) : $pick([...array_column($banks, 0), ' Test Bank ']),
                    'country' => $maybe(10) ? $pick(['E', 'ESP', '', 7]) : $pick(['ES', 'PT', 'es']),
                    'logo' => $maybe(50) ? $pick(['https://cdn.example.com/l.png', 'https://enablebanking.com/brands/ES/Test%20Bank/', 'https://enablebanking.com/brands/ES/Test%20Bank/', 'not a url', '', 'ftp://x/y.png']) : null,
                ], fn (mixed $value): bool => $value !== null) : $pick([[], ['aspsp_name' => 'Test Bank']])],
                'reauthorize' => ['POST', '/open-banking/connections/'.$target().'/reauthorize', null],
                'reconnect' => ['GET', '/open-banking/connections/'.$target().'/reconnect', null],
                'callback' => ['GET', '/open-banking/callback?'.http_build_query(array_filter([
                    'state' => $maybe(85) ? ($tokens !== [] && $maybe(85) ? $pick($tokens) : 'state-unknown') : null,
                    'code' => $maybe(85) ? $pick(['code-1', 'code-2', 'code-3', '0']) : null,
                    'error' => $maybe(20) ? $pick(['access_denied', 'server_error']) : null,
                    'error_description' => $maybe(15) ? $pick(['Cancelled by user', 'Bank says no']) : null,
                ], fn (mixed $value): bool => $value !== null)), null],
            };
            $response = $call($signedIn, $method, $uri, $body);
            $effectsAfter = $effects([$user->id, $other->id], $known);
            if (is_string($response['json']['connection_id'] ?? null) && ! in_array($response['json']['connection_id'], $known, true)) {
                $response['json']['connection_id'] = $label($response['json']['connection_id'], 'new-connection');
            }
            if (isset($response['location'])) {
                $response['location'] = strtr($response['location'], $labels);
            }
            $steps[] = [
                'op' => $op,
                'signed_in' => $signedIn !== null,
                'method' => $method,
                'uri' => $uri,
                'body' => $body,
                'answers' => $planned,
                'response' => $response,
                'sent' => $sent,
                'jobs' => array_map(fn (SyncBankingConnectionJob $job): array => [
                    in_array($job->bankingConnection->id, $known, true) ? $job->bankingConnection->id : $label($job->bankingConnection->id, 'new-connection'),
                    $job->trigger->value,
                    $job->fullSync,
                ], array_slice(Queue::pushed(SyncBankingConnectionJob::class)->all(), $pushedBefore)),
                'effects' => $effectsAfter,
            ];
        }

        $scenarios[] = ['user' => $user->id, 'other' => $other->id, 'known' => $known, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }

    $fixture['groups'][] = [...array_diff_key($group, ['users' => true]), 'scenarios' => $scenarios];
}

unlink(base_path($keyPath));
echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

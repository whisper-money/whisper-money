<?php

/*
 * What PHP's OAuth server answers to random requests, for `oauth_server_parity.rs`:
 *
 * - `authorizations`: `GET /oauth/authorize` as a guest or a user (some shared accounts, some
 *   without the API's plan, some who already let the app in), from random clients and with random
 *   parameters, some of them broken; the screen it shows or where it redirects, and then what the
 *   screen's buttons answer.
 * - `exchanges`: `POST /oauth/token` with codes and refresh tokens Passport itself issued, and with
 *   client credentials, some of them spoiled (expired, spent, another client's, a wrong verifier,
 *   redirect URI or secret, tampered with), and the rows the request left.
 *
 * Codes and refresh tokens are recorded as PHP encrypted them, under the throwaway key below, and
 * the tokens PHP answers with are recorded opened. Passport reads the real clock, so each exchange
 * says when it was made, and times are recorded relative to it.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/oauth-server-by-php.php \
 *         > rust/tests/fixtures/oauth-server-by-php.json
 */

use App\Models\User;
use Defuse\Crypto\Crypto;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Foundation\Vite;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\HtmlString;
use Illuminate\Support\Once;
use Illuminate\Support\Str;
use Laravel\Passport\Bridge\User as BridgeUser;
use Laravel\Passport\Client;
use Laravel\Passport\Passport;
use League\OAuth2\Server\AuthorizationServer;
use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261223);

$encryptionKey = str_repeat('whisper-', 4);
$pair = openssl_pkey_new(['private_key_bits' => 2048, 'private_key_type' => OPENSSL_KEYTYPE_RSA]);
openssl_pkey_export($pair, $privateKey);
config([
    'app.debug' => false,
    'app.key' => 'base64:'.base64_encode($encryptionKey),
    'app.name' => 'Whisper Money',
    'app.url' => 'http://localhost',
    'app.demo.email' => 'demo@example.test',
    'app.press.email' => 'press@example.test',
    'cache.default' => 'array',
    'session.driver' => 'array',
    'hashing.bcrypt.rounds' => 4,
    'passport.private_key' => $privateKey,
    'passport.public_key' => openssl_pkey_get_details($pair)['key'],
]);
app()->forgetInstance('encrypter');
app()->instance(Vite::class, new class extends Vite
{
    public function __invoke($entrypoints, $buildDirectory = null): HtmlString
    {
        return new HtmlString('');
    }
});

$open = fn (string $sealed): string => Crypto::decryptWithPassword($sealed, $encryptionKey);
$seal = fn (array $payload): string => Crypto::encryptWithPassword(json_encode($payload), $encryptionKey);

/** @param array<string, string> $cookies */
$send = function (string $method, string $uri, array $server = [], array $input = [], ?string $body = null, array $cookies = []): Response|Symfony\Component\HttpFoundation\Response {
    Cache::flush();
    // Passport reads a client once per process.
    Once::flush();
    $request = Request::create($uri, $method, $input, $cookies, [], $server, $body);

    return app(Kernel::class)->handle($request);
};

$answer = function (Symfony\Component\HttpFoundation\Response $response) use ($open): array {
    $location = $response->headers->get('Location');
    $code = null;
    if ($location !== null && preg_match('/([?&])code=([0-9a-f]+)/', $location, $match) === 1) {
        $code = json_decode($open($match[2]), true);
        $code['auth_code_id'] = strlen($code['auth_code_id']);
        $code['expire_time'] = (int) round(($code['expire_time'] - time()) / 60);
        $location = str_replace($match[2], '<code>', $location);
    }

    return [
        'status' => $response->getStatusCode(),
        'location' => $location,
        'code' => $code,
        'json' => json_decode((string) $response->getContent(), true),
        'headers' => array_map(fn (string $name): ?string => $response->headers->get($name), [
            'type' => 'content-type', 'challenge' => 'www-authenticate', 'pragma' => 'pragma',
            'frames' => 'x-frame-options', 'policy' => 'content-security-policy',
        ]),
    ];
};

/** The screen without what differs on every request, its whitespace between tags dropped. */
$screen = fn (string $html): string => trim(preg_replace(
    ['/<!--.*?-->/s', '/(<html[^>]*) class=""/', '/(name="(?:_token|auth_token)" value=")[^"]*/', '/textContent = .*?;/', '/\s+/', '/> /', '/ </'],
    ['', '$1', '$1', '', ' ', '>', '<'],
    $html,
));

$pkce = function (): array {
    $verifier = Str::random(mt_rand(43, 128));

    return [$verifier, rtrim(strtr(base64_encode(hash('sha256', $verifier, true)), '+/', '-_'), '=')];
};

$names = ['Claude', 'Budget Sync', "O'Brien & <b>Sons</b>", 'Aplicación ñ', ':app', 'Totally "Legit" Bank'];
$uris = [
    'https://claude.ai/api/mcp/auth_callback', 'https://claude.ai/api/mcp/auth_callback',
    'https://chatgpt.com/connector/oauth/x', 'https://www.perplexity.ai/rest/connections/oauth_callback',
    'https://claude.ai.evil.test/callback', 'https://claude.ai:8443/callback', 'http://localhost:53682/callback',
    'http://127.0.0.1/callback', 'http://127.0.0.1:4100/callback?from=cli', 'http://[::1]:9/callback',
    'https://budget-sync.test/callback', 'https://budget-sync.test/callback?tenant=a%20b', 'myapp://oauth/done',
    'com.example.app:/oauth',
];

$makeClient = function (bool $confidential, ?array $grants = null) use ($pick, $maybe, $names, $uris): array {
    $secret = $confidential ? Str::random(40) : null;
    $client = Passport::client()->forceFill([
        'name' => $pick($names),
        'secret' => $secret,
        'provider' => null,
        'redirect_uris' => array_values(array_unique($maybe(75) ? [$pick($uris)] : [$pick($uris), $pick($uris)])),
        'grant_types' => $grants ?? ['authorization_code', 'refresh_token'],
        'revoked' => false,
    ]);
    $client->save();

    return [$client->refresh(), $secret];
};

$onAnotherPort = fn (string $uri): string => preg_replace('~^(http://(?:127\.0\.0\.1|\[::1\]))(?::\d+)?~', '$1:'.mt_rand(1024, 65000), $uri);

$makeUser = function (int $index, bool $anyone = false) use ($pick, $maybe): User {
    return User::factory()->create([
        'email' => $anyone && $maybe(14) ? $pick(['demo@example.test', 'press@example.test']) : "oauth-{$index}'s@example.test",
        'locale' => $pick(['en', 'en', 'es', 'fr']),
    ]);
};

$userRows = fn (User $user): array => [
    $insert('users', 'id', [$user->id]),
    $insert('spaces', 'owner_id', [$user->id]),
    $insert('space_user', 'user_id', [$user->id]),
];
$oauthRows = fn (array $clientIds, string $userId): array => [
    $insert('oauth_clients', 'id', $clientIds),
    $insert('oauth_auth_codes', 'user_id', [$userId]),
    $insert('oauth_access_tokens', 'user_id', [$userId]),
    $insert('oauth_refresh_tokens', 'access_token_id', DB::table('oauth_access_tokens')->where('user_id', $userId)->pluck('id')->all()),
];

$authorizations = [];
for ($index = 0; $index < 360; $index++) {
    DB::beginTransaction();
    $subscriptions = $maybe(40);
    config(['subscriptions.enabled' => $subscriptions]);
    $user = $makeUser($index, true);
    [$client] = $makeClient($maybe(15), $maybe(4) ? ['client_credentials'] : null);
    if ($maybe(4)) {
        $client->forceFill(['revoked' => true])->save();
    }
    [, $challenge] = $pkce();

    foreach ($maybe(45) ? range(1, mt_rand(1, 2)) : [] as $ignored) {
        Passport::token()->forceFill([
            'id' => bin2hex(random_bytes(40)), 'user_id' => $user->id, 'client_id' => $client->id,
            'scopes' => $pick([['mcp:use'], ['mcp:use'], ['api:use'], ['api:use'], []]), 'revoked' => $maybe(15),
            'expires_at' => $maybe(15) ? now()->subDay() : now()->addYear(),
        ])->save();
    }

    $uri = $client->redirect_uris[0];
    $query = [
        'response_type' => 'code',
        'client_id' => $client->id,
        'redirect_uri' => $maybe(30) ? $onAnotherPort($uri) : $uri,
        'scope' => $pick(['mcp:use', 'mcp:use', 'mcp:use', 'api:use', 'api:use', 'api:use', ' api:use  ', 'mcp:use mcp:use', '*', 'mcp:use api:use']),
        'state' => $pick(['state-token', 'a b+c/=&?ñ', "it's", '~._-*']),
        'code_challenge' => $challenge,
        'code_challenge_method' => $pick(['S256', 'S256', 'S256', 'plain']),
    ];
    foreach (['response_type' => 2, 'client_id' => 2, 'redirect_uri' => 10, 'scope' => 12, 'state' => 12, 'code_challenge' => 5, 'code_challenge_method' => 5] as $name => $percent) {
        if ($maybe($percent)) {
            unset($query[$name]);
        }
    }
    if ($maybe(35)) {
        $query['prompt'] = $pick(['none', 'none', 'consent', 'login', 'login consent', 'none consent', 'select_account']);
    }
    if ($maybe(28)) {
        $query = [...$query, ...$pick([
            ['response_type' => 'token'], ['response_type' => ''], ['client_id' => (string) Str::uuid()], ['client_id' => 'chatgpt'],
            ['client_id' => ''], ['client_id' => [$client->id]], ['redirect_uri' => $uri.'/'], ['redirect_uri' => 'https://evil.test/cb'],
            ['redirect_uri' => [$uri]], ['scope' => 'mcp:use other'], ['scope' => "<b>'x'"], ['scope' => 'MCP:USE'], ['scope' => ['mcp:use']],
            ['state' => ['x']], ['state' => ''], ['code_challenge' => 'short'], ['code_challenge' => str_repeat('a', 129)],
            ['code_challenge' => $challenge.'!'], ['code_challenge_method' => 's256'], ['code_challenge_method' => 'none'],
            ['redirect_uri' => str_replace('http://127.0.0.1', 'http://127.0.0.1.evil.test', $uri).'x'],
        ])];
    }
    $guest = $maybe(12);
    $appearance = $pick(['system', 'light', 'dark']);

    $scenario = [
        'user' => $user->id, 'guest' => $guest, 'subscriptions' => $subscriptions, 'appearance' => $appearance,
        'uri' => '/oauth/authorize?'.http_build_query($query), 'at' => now()->toIso8601ZuluString('microsecond'),
        'inserts' => array_values(array_filter([...$userRows($user), ...$oauthRows([$client->id], $user->id)])),
    ];
    // The routes keep their controllers, and those the guard, so it is the same one throughout.
    app('auth')->guard('web')->forgetUser();
    app('session')->driver()->flush();
    if (! $guest) {
        app('auth')->guard('web')->setUser($user);
    }
    $shown = $send('GET', $scenario['uri'], cookies: ['appearance' => $appearance]);
    $scenario['answer'] = $answer($shown);
    if ($shown->getStatusCode() === 200) {
        $html = (string) $shown->getContent();
        $scenario['screen'] = hash('sha256', $screen($html));
        if (count(array_filter($authorizations, fn (array $other): bool => isset($other['html']))) < 6) {
            $scenario['html'] = $screen($html);
        }

        preg_match('/name="auth_token" value="([^"]+)"/', $html, $match);
        $method = $pick(['POST', 'POST', 'DELETE']);
        $decision = $maybe(85) ? 'as shown' : $pick(['another token', 'no token']);
        app('auth')->guard('web')->setUser($user);
        $session = collect($shown->headers->getCookies())->first(fn ($cookie) => $cookie->getName() === config('session.cookie'));
        $input = match ($decision) {
            'as shown' => ['auth_token' => $match[1]],
            'another token' => ['auth_token' => 'another'],
            'no token' => [],
        };
        $decided = $answer($send($method, '/oauth/authorize', input: $input, cookies: [$session->getName() => $session->getValue()]));
        // The `403` is a page.
        $scenario['decision'] = ['method' => $method, 'sends' => $decision, 'answer' => $decided['status'] === 403 ? ['status' => 403] : $decided];
    }
    $authorizations[] = $scenario;
    DB::rollBack();
}

/** The code Passport issues for these parameters, which `$changes` may have overridden once sealed. */
$issueCode = function (User $user, array $query, array $changes) use ($open, $seal): string {
    $server = app(AuthorizationServer::class);
    $request = Request::create('/oauth/authorize?'.http_build_query($query));
    app()->instance('request', $request);
    $authorization = $server->validateAuthorizationRequest(app(ServerRequestInterface::class));
    $authorization->setUser(new BridgeUser($user->id));
    $authorization->setAuthorizationApproved(true);
    $location = $server->completeAuthorizationRequest($authorization, app(ResponseInterface::class))->getHeader('Location')[0];
    preg_match('/[?&]code=([0-9a-f]+)/', $location, $match);

    return $changes === [] ? $match[1] : $seal([...json_decode($open($match[1]), true), ...$changes]);
};

/** The rows the request left, the new tokens' ids named by what they are. */
$rowsLeft = function (string $userId, array $clientIds, array $known): array {
    $name = fn (string $id): string => in_array($id, $known, true) ? $id : 'new';
    $minutes = fn (?string $from, string $to): int => (int) round((strtotime($to) - ($from === null ? time() : strtotime($from))) / 60);

    return [
        'codes' => DB::table('oauth_auth_codes')->where('user_id', $userId)->orderBy('id')->get(['id', 'revoked'])->map(fn ($row) => (array) $row)->all(),
        'access' => DB::table('oauth_access_tokens')->whereIn('client_id', $clientIds)->get()->map(fn ($row): array => [
            'id' => $name($row->id), 'user_id' => $row->user_id, 'client_id' => $row->client_id, 'name' => $row->name,
            'scopes' => $row->scopes, 'revoked' => $row->revoked, 'lasts' => $minutes($row->created_at, $row->expires_at),
        ])->sortBy('id')->values()->all(),
        'refresh' => DB::table('oauth_refresh_tokens')->get()->map(fn ($row): array => [
            'id' => $name($row->id), 'access_token_id' => $name($row->access_token_id), 'revoked' => $row->revoked,
        ])->sortBy('id')->values()->all(),
    ];
};

$opened = function (array $json) use ($open): array {
    $minutes = fn (float|int $from, float|int $to): int => (int) round(($to - $from) / 60);
    $claims = json_decode(base64_decode(strtr(explode('.', $json['access_token'])[1], '-_', '+/')), true);
    $refresh = isset($json['refresh_token']) ? json_decode($open($json['refresh_token']), true) : null;

    return [
        'keys' => array_keys($json), 'token_type' => $json['token_type'], 'expires_in' => (int) round($json['expires_in'] / 60),
        'access' => [
            'aud' => $claims['aud'], 'sub' => $claims['sub'], 'scopes' => $claims['scopes'], 'jti' => strlen($claims['jti']),
            'lasts' => $minutes($claims['iat'], $claims['exp']),
        ],
        'refresh' => $refresh === null ? null : [
            'client_id' => $refresh['client_id'], 'user_id' => $refresh['user_id'], 'scopes' => $refresh['scopes'],
            'refresh_token_id' => strlen($refresh['refresh_token_id']), 'linked' => $refresh['access_token_id'] === $claims['jti'],
            'lasts' => $minutes($claims['iat'], $refresh['expire_time']),
        ],
    ];
};

$exchanges = [];
$sealed = [];
$claims = [];
config(['subscriptions.enabled' => false]);
for ($index = 0; $index < 420; $index++) {
    DB::beginTransaction();
    DB::table('oauth_refresh_tokens')->delete();
    $user = $makeUser($index);
    $grant = $pick(['authorization_code', 'authorization_code', 'authorization_code', 'refresh_token', 'refresh_token', 'refresh_token', 'client_credentials']);
    [$client, $secret] = $makeClient($grant === 'client_credentials' ? $maybe(85) : $maybe(35), match (true) {
        $grant === 'client_credentials' => ['client_credentials'],
        $maybe(8) => ['authorization_code'],
        default => null,
    });
    [$other] = $makeClient(false);
    [$verifier, $challenge] = $pkce();
    $method = $pick(['S256', 'S256', 'plain']);
    $withPkce = $secret === null || $maybe(60);

    $input = ['grant_type' => $grant, 'client_id' => $client->id];
    $spoiled = $maybe(50) ? 'as it is' : $pick(match ($grant) {
        'authorization_code' => [
            'expired', 'spent', 'its row gone', 'tampered', 'not hex', 'cut short', 'missing', 'a list', 'a refresh token',
            'another client', 'no redirect', 'another redirect', 'no verifier', 'another verifier', 'short verifier', 'a verifier too many',
        ],
        'refresh_token' => [
            'expired', 'spent', 'its row gone', 'tampered', 'not hex', 'missing', 'a list', 'another client',
            'same scope', 'more scopes', 'unknown scope', 'its access token revoked',
        ],
        'client_credentials' => ['a scope', 'unknown scope', 'every scope'],
    });
    if ($grant !== 'client_credentials') {
        $scopes = $pick(['mcp:use', 'api:use', 'mcp:use', 'api:use', '*', 'mcp:use mcp:use']);
        $redirect = $maybe(85) || count($client->redirect_uris) > 1 ? $pick($client->redirect_uris) : null;
        $code = $issueCode($user, array_filter([
            'response_type' => 'code', 'client_id' => $client->id, 'redirect_uri' => $redirect, 'scope' => $scopes,
            'code_challenge' => $withPkce ? ($method === 'S256' ? $challenge : $verifier) : null,
            'code_challenge_method' => $withPkce ? $method : null,
        ]), $grant === 'authorization_code' && $spoiled === 'expired' ? ['expire_time' => time() - 5] : []);
        $sealed[] = $code;
        $exchange = array_filter([
            'grant_type' => 'authorization_code', 'client_id' => $client->id, 'client_secret' => $secret, 'code' => $code,
            'redirect_uri' => $redirect, 'code_verifier' => $withPkce ? $verifier : null,
        ]);
        $token = $code;
        if ($grant === 'authorization_code') {
            $input = $exchange;
        }
        if ($grant === 'refresh_token' || $spoiled === 'a refresh token') {
            $issued = json_decode((string) $send('POST', '/oauth/token', input: $exchange)->getContent(), true);
            if (! isset($issued['refresh_token'])) {
                DB::rollBack();

                continue;
            }
            $sealed[] = $issued['refresh_token'];
            $claims[] = base64_decode(strtr(explode('.', $issued['access_token'])[1], '-_', '+/'));
            $token = $issued['refresh_token'];
            if ($grant === 'refresh_token') {
                if ($spoiled === 'expired') {
                    $token = $seal([...json_decode($open($token), true), 'expire_time' => time() - 5]);
                }
                $input = ['grant_type' => 'refresh_token', 'client_id' => $client->id, 'refresh_token' => $token];
            } else {
                $input['code'] = $token;
            }
        }
        $name = $grant === 'refresh_token' ? 'refresh_token' : 'code';
        $table = $grant === 'refresh_token' ? 'oauth_refresh_tokens' : 'oauth_auth_codes';
        match ($spoiled) {
            'spent' => DB::table($table)->update(['revoked' => true]),
            'its row gone' => DB::table($table)->delete(),
            'its access token revoked' => DB::table('oauth_access_tokens')->update(['revoked' => true]),
            'tampered' => $input[$name] = substr_replace($token, $token[100] === 'a' ? 'b' : 'a', 100, 1),
            'not hex' => $input[$name] = $token.'zz',
            'cut short' => $input[$name] = substr($token, 0, 80),
            'missing' => $input[$name] = '',
            'a list' => $input[$name] = [$token],
            'another client' => $input = [...array_diff_key($input, ['client_secret' => true]), 'client_id' => $other->id],
            'no redirect' => $input['redirect_uri'] = '',
            'another redirect' => $input['redirect_uri'] = ($redirect ?? 'https://evil.test').'/x',
            'no verifier' => $input['code_verifier'] = '',
            'another verifier' => $input['code_verifier'] = Str::random(64),
            'short verifier' => $input['code_verifier'] = 'short',
            'a verifier too many' => $input['code_verifier'] = $verifier,
            'same scope' => $input['scope'] = $scopes === '*' ? 'mcp:use' : $scopes,
            'more scopes' => $input['scope'] = 'mcp:use api:use',
            default => null,
        };
    }
    match ($spoiled) {
        'unknown scope' => $input['scope'] = 'nope & <b>',
        'a scope' => $input['scope'] = 'api:use',
        'every scope' => $input['scope'] = '*',
        default => null,
    };

    $server = [];
    if ($secret !== null && $spoiled !== 'another client') {
        $how = $maybe(80) ? $pick(['body', 'header', 'header']) : $pick(['wrong in the body', 'wrong in the header', 'missing']);
        unset($input['client_secret']);
        match ($how) {
            'body' => $input['client_secret'] = $secret,
            'wrong in the body' => $input['client_secret'] = 'wrong',
            'header' => $server['HTTP_AUTHORIZATION'] = $pick(['Basic ', 'basic ']).base64_encode("{$client->id}:{$secret}"),
            'wrong in the header' => $server['HTTP_AUTHORIZATION'] = 'Basic '.base64_encode("{$client->id}:wrong"),
            'missing' => null,
        };
        if (isset($server['HTTP_AUTHORIZATION']) && $maybe(50)) {
            unset($input['client_id']);
        }
    }
    if ($maybe(8)) {
        match ($pick(['grant', 'no grant', 'device', 'client', 'no client', 'revoked', 'bearer'])) {
            'grant' => $input['grant_type'] = $pick(['password', 'implicit', 'AUTHORIZATION_CODE', 'urn:ietf:params:oauth:grant-type:device_code']),
            'no grant' => $input = array_diff_key($input, ['grant_type' => true]),
            'device' => $input['grant_type'] = ['authorization_code'],
            'client' => $input['client_id'] = $pick([(string) Str::uuid(), 'chatgpt']),
            'no client' => [$input, $server] = [array_diff_key($input, ['client_id' => true]), []],
            'revoked' => $client->forceFill(['revoked' => true])->save(),
            'bearer' => [$input['client_id'], $server['HTTP_AUTHORIZATION']] = ['chatgpt', 'Bearer x'],
        };
    }
    $json = $maybe(20);

    $clientIds = [$client->id, $other->id];
    $known = [...DB::table('oauth_access_tokens')->pluck('id'), ...DB::table('oauth_refresh_tokens')->pluck('id')];
    $exchangeRow = [
        'spoiled' => $spoiled, 'json' => $json, 'authorization' => $server['HTTP_AUTHORIZATION'] ?? null, 'user' => $user->id,
        'clients' => $clientIds, 'body' => $json ? json_encode($input) : http_build_query($input),
        'at' => now()->toIso8601ZuluString('microsecond'),
        'inserts' => array_values(array_filter([...$userRows($user), ...$oauthRows($clientIds, $user->id)])),
    ];
    $type = $json ? 'application/json' : 'application/x-www-form-urlencoded';
    $response = $json
        ? $send('POST', '/oauth/token', [...$server, 'CONTENT_TYPE' => $type], body: $exchangeRow['body'])
        : $send('POST', '/oauth/token', [...$server, 'CONTENT_TYPE' => $type], input: $input);
    $exchangeRow['answer'] = $answer($response);
    if ($response->getStatusCode() === 200) {
        $issued = json_decode((string) $response->getContent(), true);
        $exchangeRow['answer']['json'] = $opened($issued);
        $claims[] = base64_decode(strtr(explode('.', $issued['access_token'])[1], '-_', '+/'));
    }
    $exchangeRow['answer']['caches'] = str_contains((string) $response->headers->get('cache-control'), 'no-store') ? 'no-store' : null;
    $exchangeRow['left'] = $rowsLeft($user->id, $clientIds, $known);
    $exchanges[] = $exchangeRow;
    DB::rollBack();
}

echo json_encode([
    'encryption_key' => 'base64:'.base64_encode($encryptionKey),
    'authorizations' => $authorizations,
    'exchanges' => $exchanges,
    'sealed' => array_slice($sealed, 0, 80),
    'claims' => array_slice($claims, 0, 80),
], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

<?php

/*
 * What PHP makes of random OAuth access tokens, for `oauth_access_tokens_parity.rs`: each is minted
 * by Passport's own entity for a random user (some deleted) and client (some revoked, some bound to
 * another user provider), with random scopes and dates and a row that may be revoked or missing,
 * then sent as it is or spoiled (tampered with, unsigned, signed with another key or algorithm, cut
 * short) to `/api/v1` and `/mcp/oauth`. Recorded per request: the status, the headers and body that
 * say why it was refused, and the usage row it left. The OAuth discovery documents are recorded too,
 * for random hosts and resources.
 *
 * The signing keys are made for the run: only the public half is recorded. Passport reads the real
 * clock, so each request says when it was made.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/oauth-access-tokens-by-php.php \
 *         > rust/tests/fixtures/oauth-access-tokens-by-php.json
 */

use App\Models\ApiRequest;
use App\Models\User;
use Firebase\JWT\JWT;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;
use Laravel\Passport\Bridge\AccessToken;
use Laravel\Passport\Bridge\Client as BridgeClient;
use Laravel\Passport\Bridge\Scope;
use Laravel\Passport\Passport;
use League\OAuth2\Server\CryptKey;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261222);

$makeKey = function (): array {
    $key = openssl_pkey_new(['private_key_bits' => 2048, 'private_key_type' => OPENSSL_KEYTYPE_RSA]);
    openssl_pkey_export($key, $private);

    return [$private, openssl_pkey_get_details($key)['key']];
};
[$private, $public] = $makeKey();
[$otherPrivate] = $makeKey();
config([
    'app.debug' => false,
    'app.url' => 'http://localhost:8000',
    'cache.default' => 'array',
    'subscriptions.enabled' => false,
    'passport.private_key' => $private,
    'passport.public_key' => $public,
]);

/** Passport's JWT for these claims, signed with `$key`. */
$mint = function (string $id, string $userId, string $clientId, array $scopes, DateTimeImmutable $expiresAt, string $key): string {
    $token = new AccessToken($userId, array_map(fn (string $scope): Scope => new Scope($scope), $scopes), new BridgeClient($clientId));
    $token->setIdentifier($id);
    $token->setExpiryDateTime($expiresAt);
    $token->setPrivateKey(new CryptKey($key));

    return $token->toString();
};

$encode = fn (array $part): string => JWT::urlsafeB64Encode(json_encode($part));
$decode = fn (string $part): array => json_decode(JWT::urlsafeB64Decode($part), true);

/** The token as it is sent, by how it was spoiled. */
$spoil = function (string $how, string $jwt, string $otherJwt) use ($encode, $decode, $public): string {
    [$header, $claims, $signature] = explode('.', $jwt);
    $grown = [...$decode($claims), 'scopes' => ['api:use'], 'exp' => time() + 864000];

    return match ($how) {
        'other key' => $otherJwt,
        'claims changed' => "{$header}.{$encode($grown)}.{$signature}",
        'signature changed' => "{$header}.{$claims}.".strrev($signature),
        'unsigned' => $encode(['typ' => 'JWT', 'alg' => 'none']).".{$encode($grown)}.",
        'alg none, old signature' => $encode(['typ' => 'JWT', 'alg' => 'none']).".{$claims}.{$signature}",
        'HS256 with the public key' => JWT::encode($grown, str_pad($public, 64), 'HS256'),
        'no signature' => "{$header}.{$claims}",
        'four parts' => "{$jwt}.{$signature}",
        'not a JWT' => 'wm_api_'.Str::random(48),
        'not base64' => "{$header}.{$claims}!.{$signature}",
        'legacy shape' => mt_rand(1, 99).'|'.$jwt,
        default => $jwt,
    };
};

$call = function (string $method, string $uri, array $server, string $body = ''): array {
    Cache::flush();
    app('auth')->forgetGuards();
    ApiRequest::query()->delete();
    $response = app(Kernel::class)->handle(Request::create($uri, $method, [], [], [], $server, $body));
    $json = json_decode((string) $response->getContent(), true);
    $row = ApiRequest::query()->first();

    return [
        'status' => $response->getStatusCode(),
        'location' => $response->headers->get('Location'),
        'challenge' => $response->headers->get('WWW-Authenticate'),
        'json' => $json,
        'recorded' => $row === null ? null : [
            ...$row->only(['user_id', 'endpoint', 'oauth_client_id', 'status']),
            'credential' => $row->credential->value,
        ],
    ];
};

$scenarios = [];
for ($index = 0; $index < 400; $index++) {
    DB::beginTransaction();
    $user = User::factory()->create(['email' => "oauth-{$index}@example.test"]);
    $client = Passport::client()->forceFill([
        'name' => 'App '.$index,
        'secret' => null,
        'provider' => $pick([null, null, null, null, 'users', 'users', '', 'admins']),
        'redirect_uris' => ['https://claude.ai/api/mcp/auth_callback'],
        'grant_types' => ['authorization_code', 'refresh_token'],
        'revoked' => $maybe(8),
    ]);
    $client->save();

    $id = bin2hex(random_bytes(40));
    $scopes = $pick([['api:use'], ['api:use'], ['api:use'], ['mcp:use'], ['mcp:use'], ['api:use', 'mcp:use'], ['*'], ['other'], []]);
    $expiresAt = new DateTimeImmutable($maybe(12) ? '-'.mt_rand(1, 400).' hours' : '+'.mt_rand(1, 8760).' hours');
    $userId = $maybe(4) ? $pick([(string) Str::uuid(), $client->id, 'nobody']) : $user->id;
    $clientId = $maybe(4) ? $pick([(string) Str::uuid(), 'not-a-client']) : $client->id;
    $hasRow = ! $maybe(7);
    if ($hasRow) {
        Passport::token()->forceFill([
            'id' => $id, 'user_id' => $user->id, 'client_id' => $client->id, 'scopes' => $scopes,
            'revoked' => $maybe(10), 'expires_at' => $expiresAt,
        ])->save();
    }
    if ($maybe(6)) {
        $user->delete();
    }

    $how = $maybe(55) ? 'as it is' : $pick([
        'other key', 'claims changed', 'signature changed', 'unsigned', 'alg none, old signature',
        'HS256 with the public key', 'no signature', 'four parts', 'not a JWT', 'not base64', 'legacy shape',
    ]);
    $bearer = $spoil(
        $how,
        $mint($id, $userId, $clientId, $scopes, $expiresAt, $private),
        $mint($id, $userId, $clientId, $scopes, $expiresAt, $otherPrivate),
    );
    $authorization = ($maybe(85) ? 'Bearer ' : $pick(['bearer ', 'BEARER ', 'Bearer  ', 'Basic ', ''])).$bearer;
    $accept = $pick(['application/json', 'application/json, text/event-stream', 'text/event-stream, application/json', '*/*', 'text/html']);

    $scenario = [
        'spoiled' => $how,
        'authorization' => $authorization,
        'accept' => $accept,
        'at' => now()->addSeconds(1)->toIso8601ZuluString('microsecond'),
        'inserts' => array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'owner_id', [$user->id]),
            $insert('space_user', 'user_id', [$user->id]),
            $insert('oauth_clients', 'id', [$client->id]),
            $insert('oauth_access_tokens', 'id', [$id]),
        ])),
    ];
    $scenario['api'] = $call('GET', '/api/v1/spaces', ['HTTP_ACCEPT' => 'application/json', 'HTTP_AUTHORIZATION' => $authorization]);
    $mcp = $call('POST', '/mcp/oauth', [
        'HTTP_ACCEPT' => $accept, 'HTTP_AUTHORIZATION' => $authorization, 'CONTENT_TYPE' => 'application/json',
    ], json_encode(['jsonrpc' => '2.0', 'id' => 1, 'method' => 'tools/list']));
    // Past the token check, the answer is the MCP server's.
    $scenario['mcp'] = $mcp['status'] === 200 ? ['status' => 200] : array_diff_key($mcp, ['recorded' => true]);
    // A `403` a browser asked for is a page.
    if ($scenario['mcp']['status'] !== 200 && ! str_contains($accept, 'json')) {
        unset($scenario['mcp']['json']);
    }
    $scenarios[] = $scenario;
    DB::rollBack();
}

$documents = [];
for ($index = 0; $index < 60; $index++) {
    $server = $pick([null, null, 'https://oauth.whisper.money']);
    config(['mcp.authorization_server' => $server]);
    $origin = $pick(['https://whisper.money', 'https://oauth.whisper.money', 'http://localhost:8000', 'http://127.0.0.1:8123']);
    $path = $pick([
        '/.well-known/oauth-protected-resource', '/.well-known/oauth-protected-resource/mcp/oauth',
        '/.well-known/oauth-protected-resource/api/v1', '/.well-known/oauth-protected-resource/api/v1/spaces',
        '/.well-known/oauth-protected-resource/api/v10', '/.well-known/oauth-protected-resource/'.Str::random(6),
        '/.well-known/oauth-authorization-server', '/.well-known/oauth-authorization-server/mcp/oauth',
    ]);
    $response = app(Kernel::class)->handle(Request::create($origin.$path));
    $documents[] = [
        'authorization_server' => $server, 'origin' => $origin, 'path' => $path,
        'status' => $response->getStatusCode(), 'json' => json_decode((string) $response->getContent(), true),
    ];
}

echo json_encode(['public_key' => $public, 'scenarios' => $scenarios, 'documents' => $documents], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

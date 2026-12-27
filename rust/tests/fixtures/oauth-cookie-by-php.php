<?php

/*
 * What PHP makes of Passport's `laravel_token` cookie, for `oauth_cookie_parity.rs`: cookies of
 * random users (some deleted or unknown) and dates, as `ApiTokenCookieFactory` makes them or
 * spoiled, sent to `/api/v1` and `/mcp/oauth` with the CSRF token they were made for, another or
 * none, in either header, with or without an `Authorization` header.
 *
 * The app key is this script's own. PHP reads the real clock, so each request says when it was made.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/oauth-cookie-by-php.php \
 *         > rust/tests/fixtures/oauth-cookie-by-php.json
 */

use App\Models\User;
use Firebase\JWT\JWT;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Cookie\CookieValuePrefix;
use Illuminate\Encryption\Encrypter;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261225);

$key = str_repeat('k', 32);
$otherKey = str_repeat('o', 32);
config([
    'app.debug' => false,
    'app.url' => 'http://localhost:8000',
    'app.key' => 'base64:'.base64_encode($key),
    'cache.default' => 'array',
    'subscriptions.enabled' => false,
]);
app()->instance('encrypter', $encrypter = new Encrypter($key, 'AES-256-CBC'));
$otherEncrypter = new Encrypter($otherKey, 'AES-256-CBC');

$encode = fn (array $part): string => JWT::urlsafeB64Encode(json_encode($part));
$encrypted = fn (string $name, string $value): string => $encrypter->encrypt(CookieValuePrefix::create($name, $key).$value, false);

$cookieOf = function (string $how, array $claims) use ($encode, $encrypted, $encrypter, $otherEncrypter, $key, $otherKey): ?string {
    $jwt = JWT::encode($claims, $key, 'HS256');
    [$header, $body, $signature] = explode('.', $jwt);

    return match ($how) {
        'missing' => null,
        'not encrypted' => $jwt,
        'no prefix' => $encrypter->encrypt($jwt, false),
        'prefix of another cookie' => $encrypted('laravel_session', $jwt),
        'encrypted with another key' => $otherEncrypter->encrypt(CookieValuePrefix::create('laravel_token', $otherKey).$jwt, false),
        'signed with another key' => $encrypted('laravel_token', JWT::encode($claims, $otherKey, 'HS256')),
        'HS512' => $encrypted('laravel_token', JWT::encode($claims, str_repeat($key, 2), 'HS512')),
        'unsigned' => $encrypted('laravel_token', $encode(['typ' => 'JWT', 'alg' => 'none']).".{$body}."),
        'claims changed' => $encrypted('laravel_token', "{$header}.{$encode([...$claims, 'exp' => time() + 99999])}.{$signature}"),
        'cut short' => $encrypted('laravel_token', "{$header}.{$body}"),
        'four parts' => $encrypted('laravel_token', "{$jwt}.{$signature}"),
        'no user' => $encrypted('laravel_token', JWT::encode(array_diff_key($claims, ['sub' => 1]), $key, 'HS256')),
        'no CSRF token' => $encrypted('laravel_token', JWT::encode(array_diff_key($claims, ['csrf' => 1]), $key, 'HS256')),
        'not a JWT' => $encrypted('laravel_token', 'nothing'),
        'short' => $encrypter->encrypt('short', false),
        'junk' => 'junk',
        default => $encrypted('laravel_token', $jwt),
    };
};

$call = function (string $method, string $uri, array $headers, ?string $cookie): array {
    Cache::flush();
    app('auth')->forgetGuards();
    $server = ['CONTENT_TYPE' => 'application/json'];
    foreach ($headers as $name => $value) {
        $server['HTTP_'.strtoupper(strtr($name, '-', '_'))] = $value;
    }
    $response = app(Kernel::class)->handle(Request::create(
        $uri, $method, [], $cookie === null ? [] : ['laravel_token' => $cookie], [], $server,
        $method === 'POST' ? '{"jsonrpc":"2.0","id":1,"method":"ping"}' : null,
    ));

    return $response->getStatusCode() === 200 ? ['status' => 200] : [
        'status' => $response->getStatusCode(),
        'challenge' => $response->headers->get('WWW-Authenticate'),
        'json' => json_decode((string) $response->getContent(), true),
    ];
};

$scenarios = [];
for ($index = 0; $index < 400; $index++) {
    DB::beginTransaction();
    $user = User::factory()->create(['email' => "cookie-{$index}@example.test"]);
    $csrf = Str::random(40);
    $claims = [
        'sub' => $maybe(5) ? $pick([(string) Str::uuid(), 'nobody', '']) : $user->id,
        'csrf' => $csrf,
        'exp' => time() + ($maybe(12) ? -mt_rand(1, 9000) : mt_rand(60, 9000)),
    ];
    if ($maybe(6)) {
        $user->delete();
    }

    $how = $maybe(60) ? 'as it is' : $pick([
        'missing', 'not encrypted', 'no prefix', 'prefix of another cookie', 'encrypted with another key', 'signed with another key',
        'HS512', 'unsigned', 'claims changed', 'cut short', 'four parts', 'no user', 'no CSRF token', 'not a JWT', 'short', 'junk',
    ]);
    $right = ['X-CSRF-TOKEN' => $csrf];
    $rightCookie = ['X-XSRF-TOKEN' => $encrypted('XSRF-TOKEN', $csrf)];
    $headers = ['Accept' => 'application/json'] + $pick([
        $right, $right, $right, $rightCookie, $rightCookie, $right + ['X-XSRF-TOKEN' => 'junk'], ['X-CSRF-TOKEN' => ''] + $rightCookie,
        ['X-CSRF-TOKEN' => 'wrong'] + $rightCookie, ['X-CSRF-TOKEN' => strtolower($csrf)], ['X-CSRF-TOKEN' => ''],
        ['X-XSRF-TOKEN' => $csrf], ['X-XSRF-TOKEN' => $encrypter->encrypt($csrf, false)], ['X-XSRF-TOKEN' => $encrypted('XSRF-TOKEN', 'wrong')], [],
    ]);
    if ($maybe(15)) {
        $headers['Authorization'] = $pick(['Bearer junk', 'Bearer ', 'Basic dTpw', 'junk']);
    }
    $cookie = $cookieOf($how, $claims);

    $scenarios[] = [
        'made' => $how,
        'cookie' => $cookie,
        'headers' => $headers,
        'at' => now()->toIso8601ZuluString('microsecond'),
        'inserts' => array_values(array_filter([$insert('users', 'id', [$user->id])])),
        'api' => $call('GET', '/api/v1/spaces', $headers, $cookie),
        'mcp' => $call('POST', '/mcp/oauth', $headers, $cookie),
    ];
    DB::rollBack();
}

echo json_encode(['key' => config('app.key'), 'scenarios' => $scenarios], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

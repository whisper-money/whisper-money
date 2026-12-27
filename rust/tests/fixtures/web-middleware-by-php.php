<?php

/*
 * What Laravel's own middleware and timebox add around the PHP app's routes, for `web_middleware_parity.rs`:
 *
 * - `requests`: random requests to throttled routes, a few seconds or a whole window apart, each with its
 *   status and the limiter's headers. Two users and a guest share counts the way PHP's keys make them.
 * - `emails`: which `throttle:login` keys random addresses fall under.
 * - `ignored` and `same_letter`: the characters MySQL doesn't see when it looks an address up, and those it
 *   takes for a letter or digit that PHP's key takes for it too.
 * - `waits`: whether each way of checking a password or a reset token waits its timebox out.
 * - `pages` and `tags`: the `Link` header of each page, and the preloads of random pairs of entries, over
 *   a random `manifest`. PHP's URLs are absolute and Rust's aren't, so the origin is left out.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php -d memory_limit=1G \
 *         rust/tests/fixtures/web-middleware-by-php.php > rust/tests/fixtures/web-middleware-by-php.json
 */

use App\Models\User;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Foundation\Vite;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Facade;
use Illuminate\Support\Facades\File;
use Illuminate\Support\Facades\Notification;
use Illuminate\Support\Facades\Password;
use Illuminate\Support\Facades\RateLimiter;
use Illuminate\Support\Facades\URL;
use Illuminate\Support\Sleep;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261226);
Notification::fake();
Sleep::fake();
config(['app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array', 'app.url' => 'http://localhost', 'inertia.ssr.enabled' => false]);
URL::forceRootUrl('http://localhost');
$at = Carbon::parse('2027-03-10 12:00:00');
Carbon::setTestNow($at);

$pick = fn (array $values): mixed => $values[mt_rand(0, count($values) - 1)];
$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}

    public function send(?User $user, string $method, string $uri, array $body = [], array $headers = [])
    {
        app('auth')->forgetGuards();
        app('session')->driver()->flush();
        app()->forgetInstance(Vite::class);
        Facade::clearResolvedInstance(Vite::class);
        if ($user !== null) {
            $this->actingAs($user->fresh());
        }

        return $this->call($method, $uri, server: $this->transformHeadersToServerVars(['Content-Type' => 'application/json', ...$headers]), content: json_encode($body, JSON_THROW_ON_ERROR));
    }
};

DB::beginTransaction();
Cache::store(config('cache.limiter'))->flush();

$users = [User::factory()->onboarded()->create(), User::factory()->onboarded()->create()];

// `[who may send it, method, path, body, weight]`: bodies that are refused, so that no request changes the next one.
$routes = [
    ['user', 'GET', '/api/exchange-rate', [], 4],
    ['user', 'POST', '/api/converted-amounts', [], 6],
    ['user', 'POST', '/api/import/column-suggestions', [], 4],
    ['user', 'PUT', '/settings/password', [], 3],
    ['user', 'POST', '/email/verification-notification', [], 2],
    ['user', 'PATCH', '/settings/profile', ['password' => 'wrong'], 6],
    ['user', 'PATCH', '/settings/profile', ['password' => ' '], 1],
    ['user', 'POST', '/transactions/export', ['ids' => 'none'], 6],
    ['user', 'POST', '/onboarding/import-link', [], 2],
    ['any', 'GET', '/open-banking/callback', [], 6],
    ['guest', 'GET', '/api/v1/openapi.json', [], 2],
    ['guest', 'POST', '/two-factor-challenge', ['code' => '000000'], 4],
    ['guest', 'POST', '/login', ['email' => 'a', 'password' => 'wrong'], 6],
];
$deck = array_merge(...array_map(fn (array $route): array => array_fill(0, $route[4], $route), $routes));
$emails = ['jose@example.com', 'José@Example.com', ' jose@example.com ', 'josé@example.com', 'maria@example.com', 'MARÍA@example.com'];

$requests = [];
for ($i = 0; $i < 500; $i++) {
    $after = match (true) {
        mt_rand(1, 90) === 1 => 3600,
        mt_rand(1, 40) === 1 => $pick([59, 60, 61]),
        default => $pick([0, 0, 0, 0, 0, 0, 1]),
    };
    Carbon::setTestNow($at = $at->copy()->addSeconds($after));
    [$who, $method, $uri, $body] = $pick($deck);
    if ($uri === '/login') {
        $body['email'] = $pick($emails);
    }
    $user = match ($who) {
        'user' => mt_rand(1, 4) === 1 ? 1 : 0,
        'any' => $pick([null, 0]),
        default => null,
    };
    $json = (bool) mt_rand(0, 1);
    $response = $client->send($user === null ? null : $users[$user], $method, $uri, $body, ['Accept' => $json ? 'application/json' : 'text/html', 'Referer' => 'http://localhost/start']);

    $requests[] = [
        'after' => $after, 'user' => $user, 'method' => $method, 'uri' => $uri, 'body' => $body, 'json' => $json,
        'status' => $response->getStatusCode(),
        'message' => $json && $response->getStatusCode() === 429 ? $response->json('message') : null,
        'limiter' => array_map(fn (string $name): ?string => $response->headers->get($name), ['x-ratelimit-limit', 'x-ratelimit-remaining', 'retry-after', 'x-ratelimit-reset']),
    ];
}

// Which addresses share a count: each with the key's readable part.
$letters = [...mb_str_split('abcXYZ019.+-_áàâäãåÁÉéèêëíïñÑóôöõøÓúüÜçÇßæœŒłŁšžŠŽčćđğışțřýÿþðАБвгжяΑβγδ北京あア한אبé¡¿€'), '👍'];
$byKey = [];
$limiter = RateLimiter::limiter('login');
for ($i = 0; $i < 200; $i++) {
    $email = implode('', array_map(fn (): string => $pick($letters), range(1, mt_rand(1, 5)))).'@example.com';
    $request = Request::create('/login', 'POST', ['email' => $email], server: ['REMOTE_ADDR' => '127.0.0.1']);
    $byKey[] = ['email' => $email, 'key' => $limiter($request)->key];
}

$weights = [];
foreach (array_chunk(array_filter(range(1, 0x1FFFF), fn (int $code): bool => $code < 0xD800 || $code > 0xDFFF), 2000) as $codes) {
    $characters = implode(' union all ', array_map(fn (int $code): string => "select $code code, convert(0x".bin2hex(mb_chr($code)).' using utf8mb4) collate utf8mb4_unicode_ci letter', $codes));
    foreach (DB::select("select code, hex(weight_string(letter)) weight from ($characters) characters") as $row) {
        $weights[$row->code] = $row->weight;
    }
}
$ignored = implode('', array_map(mb_chr(...), array_keys($weights, '', true)));
$sameLetter = [];
foreach ([...range('a', 'z'), ...array_map(strval(...), range(0, 9))] as $letter) {
    $same = array_filter(array_map(mb_chr(...), array_keys($weights, $weights[ord($letter)], true)), fn (string $character): bool => Str::transliterate(Str::lower($character)) === $letter);
    $sameLetter[$letter] = implode('', $same);
}

$waits = [];
$reader = User::factory()->withoutTwoFactor()->onboarded()->create(['email' => 'reader@example.com']);
$waited = function (string $name, ?User $user, string $uri, array $body) use ($client, &$waits): void {
    $slept = false;
    Sleep::fake();
    Sleep::whenFakingSleep(function () use (&$slept): void {
        $slept = true;
    });
    $response = $client->send($user, 'POST', $uri, $body, ['Accept' => 'application/json']);
    $waits[] = ['name' => $name, 'signed_in' => $user !== null, 'uri' => $uri, 'body' => $body, 'status' => $response->getStatusCode(), 'waits' => $slept];
};
Cache::store(config('cache.limiter'))->flush();
$waited('sign in', null, '/login', ['email' => 'reader@example.com', 'password' => 'password']);
$waited('wrong password', null, '/login', ['email' => 'reader@example.com', 'password' => 'wrong']);
$waited('nobody', null, '/login', ['email' => 'nobody@example.com', 'password' => 'password']);
$waited('no password', null, '/login', ['email' => 'reader@example.com']);
$waited('confirm with a wrong password', $reader, '/user/confirm-password', ['password' => 'wrong']);
$waited('confirm without a password', $reader, '/user/confirm-password', []);
// Last: the route keeps its controller, whose timebox returns early from then on, which a new request's doesn't.
$waited('confirm', $reader, '/user/confirm-password', ['password' => 'password']);
$waited('ask for a link', null, '/forgot-password', ['email' => 'reader@example.com']);
$waited('ask for a link too soon', null, '/forgot-password', ['email' => 'reader@example.com']);
$waited('ask for a link for nobody', null, '/forgot-password', ['email' => 'nobody@example.com']);
$waited('ask for a link for no address', null, '/forgot-password', ['email' => 'nobody']);
$new = ['password' => 'a-new-password-1', 'password_confirmation' => 'a-new-password-1'];
$waited('reset for nobody', null, '/reset-password', ['email' => 'nobody@example.com', 'token' => 'x', ...$new]);
$waited('reset with a bad token', null, '/reset-password', ['email' => 'reader@example.com', 'token' => 'x', ...$new]);
$token = Password::broker()->createToken($reader);
$waited('reset without the confirmation', null, '/reset-password', ['email' => 'reader@example.com', 'token' => $token, 'password' => 'a-new-password-1']);
$waited('reset', null, '/reset-password', ['email' => 'reader@example.com', 'token' => $token, ...$new]);
foreach ($waits as &$wait) {
    if (($wait['body']['token'] ?? null) === $token) {
        $wait['body']['token'] = 'valid';
    }
}
unset($wait);

// Entries that import shared chunks, which import others, with styles at every depth.
$pages = ['auth/login', 'auth/register', 'auth/forgot-password', 'privacy', 'terms'];
$entries = ['resources/js/app.tsx', ...array_map(fn (string $page): string => "resources/js/pages/$page.tsx", $pages)];
for ($i = 0; $i < 20; $i++) {
    $entries[] = "resources/js/pages/random-$i.tsx";
}
$manifest = [];
$styles = array_map(fn (int $i): string => "assets/style-$i.css", range(0, 5));
foreach ($styles as $i => $style) {
    $manifest["resources/css/style-$i.css"] = ['file' => $style, 'src' => "resources/css/style-$i.css"];
}
$some = fn (array $values, int $most): array => array_values(array_intersect_key($values, array_flip((array) array_rand($values, max(1, mt_rand(0, $most))))));
$chunks = array_map(fn (int $i): string => "_chunk-$i.js", range(0, 14));
foreach ($chunks as $i => $chunk) {
    $manifest[$chunk] = array_filter(['file' => "assets/chunk-$i.js", 'name' => "chunk-$i", 'imports' => mt_rand(0, 2) > 0 ? $some($chunks, 3) : [], 'css' => mt_rand(0, 3) === 0 ? $some($styles, 2) : []]);
}
foreach ($entries as $i => $entry) {
    $manifest[$entry] = array_filter(['file' => "assets/entry-$i.js", 'src' => $entry, 'isEntry' => true, 'imports' => mt_rand(0, 4) > 0 ? $some([...$chunks, 'resources/js/app.tsx'], 5) : [], 'css' => mt_rand(0, 3) === 0 ? $some($styles, 2) : []]);
}
$entries[] = 'resources/css/style-0.css';

$public = sys_get_temp_dir().'/web-middleware-by-php-'.getmypid();
File::ensureDirectoryExists("$public/build");
File::put("$public/build/manifest.json", json_encode($manifest, JSON_THROW_ON_ERROR));
app()->usePublicPath($public);
$relative = fn (?string $text): ?string => $text === null ? null : str_replace('http://localhost/', '/', $text);

$visited = [];
foreach ([...array_map(fn (string $page): string => '/'.str_replace('auth/', '', $page), $pages), '/dashboard', '/up', '/api/exchange-rate', '/no-such-page'] as $uri) {
    foreach (['html', 'inertia'] as $as) {
        $headers = $as === 'inertia' ? ['X-Inertia' => 'true', 'X-Inertia-Version' => hash_file('xxh128', "$public/build/manifest.json")] : [];
        $response = $client->send(null, 'GET', $uri, [], ['Accept' => 'text/html', ...$headers]);
        $visited[] = ['uri' => $uri, 'as' => $as, 'status' => $response->getStatusCode(), 'link' => $relative($response->headers->get('Link'))];
    }
}

$tags = [];
for ($i = 0; $i < 150; $i++) {
    $pair = mt_rand(0, 5) === 0 ? [$pick($entries)] : [$pick($entries), $pick($entries)];
    $vite = new Vite;
    preg_match_all('/<(?:link|script)[^>]*>(?:<\/script>)?/', $relative((string) $vite($pair)), $matches);
    $tags[] = [
        'entries' => $pair,
        'tags' => array_map(fn (string $tag): string => str_replace([' />', ' data-navigate-track="reload"'], ['>', ''], $tag), $matches[0]),
    ];
}
File::deleteDirectory($public);
DB::rollBack();

echo json_encode(['at' => '2027-03-10T12:00:00Z', 'requests' => $requests, 'emails' => $byKey, 'ignored' => $ignored, 'same_letter' => (object) $sameLetter, 'waits' => $waits, 'manifest' => $manifest, 'pages' => $visited, 'tags' => $tags], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR), "\n";

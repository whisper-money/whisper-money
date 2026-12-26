<?php

/*
 * PHP's "remember me" cookie, for `php_remember_cookie.rs`: the one `SessionGuard::login()` queues for
 * a user, encrypted by `EncryptCookies`, and spoiled copies of it, each with whether `SessionGuard`
 * signs its user in.
 *
 * The app key is this script's own.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/remember-cookie-by-php.php \
 *         > rust/tests/fixtures/remember-cookie-by-php.json
 */

use App\Models\User;
use Illuminate\Cookie\CookieValuePrefix;
use Illuminate\Cookie\Middleware\EncryptCookies;
use Illuminate\Encryption\Encrypter;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\Auth;
use Illuminate\Support\Facades\Cookie;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

$key = str_repeat('k', 32);
$otherKey = str_repeat('o', 32);
config(['app.key' => 'base64:'.base64_encode($key)]);
app()->instance('encrypter', $encrypter = new Encrypter($key, 'AES-256-CBC'));
$middleware = new EncryptCookies($encrypter);

DB::beginTransaction();
$user = User::factory()->create(['email' => 'remembered@example.test', 'remember_token' => Str::random(60)]);

$guard = Auth::guard('web');
$name = $guard->getRecallerName();
$guard->login($user, true);
$value = Cookie::queued($name)->getValue();
$cookie = $middleware->handle(new Request, fn (): Response => (new Response)->withCookie(Cookie::queued($name)))
    ->headers->getCookies()[0]->getValue();

$encrypt = fn (string $value, string $for, Encrypter $with): string => $with->encrypt(CookieValuePrefix::create($for, $with->getKey()).$value, false);
$encrypted = fn (string $value): string => $encrypt($value, $name, $encrypter);
[$id, $token, $hash] = explode('|', $value);
$payload = json_decode(base64_decode($cookie), true);
$tampered = [...$payload, 'mac' => strrev($payload['mac'])];

$cookies = [
    'as it is' => $cookie,
    'the bare password hash' => $encrypted("{$id}|{$token}|{$user->password}"),
    'a fourth segment' => $encrypted("{$value}|more"),
    'another token' => $encrypted("{$id}|".Str::random(60)."|{$hash}"),
    'no token' => $encrypted("{$id}||{$hash}"),
    'another password' => $encrypted("{$id}|{$token}|".$guard->hashPasswordForCookie('another')),
    'no password' => $encrypted("{$id}|{$token}|"),
    'two segments' => $encrypted("{$id}|{$token}"),
    'an unknown user' => $encrypted(Str::uuid()."|{$token}|{$hash}"),
    'not an id' => $encrypted("nobody|{$token}|{$hash}"),
    'another MAC' => base64_encode(json_encode($tampered)),
    'another key' => $encrypt($value, $name, new Encrypter($otherKey, 'AES-256-CBC')),
    'made for another cookie' => $encrypt($value, 'remember_web', $encrypter),
    'not encrypted' => $value,
];

$signsIn = function (string $cookie) use ($middleware, $name, $user): bool {
    Auth::forgetGuards();
    session()->flush();
    $request = Request::create('/dashboard', cookies: [$name => $cookie]);

    $middleware->handle($request, function (Request $request) use (&$found): Response {
        app()->instance('request', $request);
        $found = Auth::guard('web')->user();

        return new Response;
    });

    return $found?->is($user) ?? false;
};

$scenarios = [];
foreach ($cookies as $made => $cookie) {
    $scenarios[] = ['made' => $made, 'cookie' => $cookie, 'signs_in' => $signsIn($cookie)];
}

$inserts = [$insert('users', 'id', [$user->id])];
$whole = $cookies['as it is'];
$changes = [];
foreach ([
    'password changed' => ['password' => bcrypt('new-password')],
    'signed out elsewhere' => ['remember_token' => Str::random(60)],
    'token cleared' => ['remember_token' => null],
    'token emptied' => ['remember_token' => ''],
    'deleted' => ['deleted_at' => now()],
] as $made => $change) {
    DB::beginTransaction();
    DB::table('users')->where('id', $user->id)->update($change);
    $changes[] = ['made' => $made, 'inserts' => [$insert('users', 'id', [$user->id])], 'signs_in' => $signsIn($whole)];
    DB::rollBack();
}
DB::rollBack();

echo json_encode([
    'key' => config('app.key'),
    'name' => $name,
    'inserts' => $inserts,
    'cookies' => $scenarios,
    'changes' => $changes,
], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT | JSON_THROW_ON_ERROR), "\n";

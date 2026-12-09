<?php

use App\Models\User;
use Inertia\Testing\AssertableInertia as Assert;
use PragmaRX\Google2FA\Google2FA;

/*
 * Fortify's two-factor routes as the settings page drives them: enable,
 * confirm with a TOTP code, read the QR code / secret / recovery codes,
 * regenerate the codes and disable. Every one of them sits behind
 * `password.confirm`, so each test confirms the password over HTTP first
 * (never through the session directly) and stays portable.
 */

function confirmPasswordOverHttp(User $user): void
{
    test()->actingAs($user)
        ->post(route('password.confirm.store'), ['password' => 'password'])
        ->assertSessionHasNoErrors();
}

function enableTwoFactorOverHttp(User $user): void
{
    confirmPasswordOverHttp($user);

    test()->post(route('two-factor.enable'))->assertRedirect();
}

function currentTwoFactorCode(User $user): string
{
    return app(Google2FA::class)->getCurrentOtp(decrypt($user->fresh()->two_factor_secret));
}

/**
 * The code of the next 30-second window, which Fortify's one-window leeway
 * accepts: a code is accepted only once, so the current one is spent as soon
 * as it confirmed two-factor.
 */
function nextTwoFactorCode(User $user): string
{
    $google2fa = app(Google2FA::class);

    return $google2fa->oathTotp(decrypt($user->fresh()->two_factor_secret), $google2fa->getTimestamp() + 1);
}

test('the two-factor endpoints ask for the password first', function (string $method, string $route) {
    $user = User::factory()->withoutTwoFactor()->create();

    $this->actingAs($user)->call($method, route($route))
        ->assertRedirect(route('password.confirm'));

    $this->json($method, route($route))
        ->assertStatus(423)
        ->assertJsonPath('message', 'Password confirmation required.');
})->with([
    'enable' => ['POST', 'two-factor.enable'],
    'confirm' => ['POST', 'two-factor.confirm'],
    'disable' => ['DELETE', 'two-factor.disable'],
    'qr code' => ['GET', 'two-factor.qr-code'],
    'secret key' => ['GET', 'two-factor.secret-key'],
    'recovery codes' => ['GET', 'two-factor.recovery-codes'],
    'regenerate recovery codes' => ['POST', 'two-factor.regenerate-recovery-codes'],
]);

test('the two-factor endpoints send a first-time guest to the sign-up form', function (string $method, string $route) {
    $this->call($method, route($route))->assertRedirect(route('register'));

    $this->json($method, route($route))->assertUnauthorized();
})->with([
    'enable' => ['POST', 'two-factor.enable'],
    'qr code' => ['GET', 'two-factor.qr-code'],
    'disable' => ['DELETE', 'two-factor.disable'],
]);

test('enabling two-factor stores an unconfirmed secret and eight recovery codes', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    confirmPasswordOverHttp($user);

    $this->from(route('two-factor.show'))
        ->post(route('two-factor.enable'))
        ->assertRedirect(route('two-factor.show'))
        ->assertSessionHas('status', 'two-factor-authentication-enabled');

    $user->refresh();

    expect($user->two_factor_secret)->not->toBeNull()
        ->and(decrypt($user->two_factor_secret))->toHaveLength(16)
        ->and(json_decode(decrypt($user->two_factor_recovery_codes), true))->toHaveCount(8)
        ->and($user->two_factor_confirmed_at)->toBeNull();
});

test('enabling two-factor answers JSON requests with an empty 200', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    confirmPasswordOverHttp($user);

    $this->postJson(route('two-factor.enable'))->assertOk();

    expect($user->fresh()->two_factor_secret)->not->toBeNull();
});

test('enabling two-factor again keeps the secret already set', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);
    $secret = decrypt($user->fresh()->two_factor_secret);

    $this->postJson(route('two-factor.enable'))->assertOk();

    expect(decrypt($user->fresh()->two_factor_secret))->toBe($secret);
});

test('the QR code is an SVG for the pending secret', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);

    $response = $this->getJson(route('two-factor.qr-code'))->assertOk();

    expect($response->json('svg'))->toStartWith('<svg')
        ->and($response->json('url'))->toStartWith('otpauth://totp/')
        ->and($response->json('url'))->toContain('secret='.decrypt($user->fresh()->two_factor_secret));
});

test('the QR code is empty while two-factor is off', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    confirmPasswordOverHttp($user);

    $this->getJson(route('two-factor.qr-code'))->assertOk()->assertExactJson([]);
});

test('the secret key endpoint returns the decrypted secret', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);

    $this->getJson(route('two-factor.secret-key'))
        ->assertOk()
        ->assertExactJson(['secretKey' => decrypt($user->fresh()->two_factor_secret)]);
});

test('the secret key endpoint is a 404 while two-factor is off', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    confirmPasswordOverHttp($user);

    $this->getJson(route('two-factor.secret-key'))
        ->assertNotFound()
        ->assertJsonPath('message', 'Two factor authentication has not been enabled.');
});

test('a valid code confirms two-factor', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);

    $this->from(route('two-factor.show'))
        ->post(route('two-factor.confirm'), ['code' => currentTwoFactorCode($user)])
        ->assertRedirect(route('two-factor.show'))
        ->assertSessionHas('status', 'two-factor-authentication-confirmed');

    expect($user->fresh()->two_factor_confirmed_at)->not->toBeNull();
});

test('a valid code confirms two-factor with an empty 200 for JSON requests', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);

    $this->postJson(route('two-factor.confirm'), ['code' => currentTwoFactorCode($user)])->assertOk();

    expect($user->fresh()->two_factor_confirmed_at)->not->toBeNull();
});

test('a wrong code does not confirm two-factor', function (array $payload) {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);

    $this->from(route('two-factor.show'))
        ->post(route('two-factor.confirm'), $payload)
        ->assertRedirect(route('two-factor.show'))
        ->assertSessionHasErrorsIn('confirmTwoFactorAuthentication', [
            'code' => 'The provided two factor authentication code was invalid.',
        ]);

    expect($user->fresh()->two_factor_confirmed_at)->toBeNull();
})->with([
    'wrong code' => [['code' => '000000']],
    'no code' => [[]],
]);

test('the recovery codes are listed decrypted', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);

    $codes = $this->getJson(route('two-factor.recovery-codes'))->assertOk()->json();

    expect($codes)->toBe(json_decode(decrypt($user->fresh()->two_factor_recovery_codes), true))
        ->and($codes)->toHaveCount(8)
        ->and($codes[0])->toMatch('/^[A-Za-z0-9]{10}-[A-Za-z0-9]{10}$/');
});

test('the recovery codes are an empty list while two-factor is off', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    confirmPasswordOverHttp($user);

    $this->getJson(route('two-factor.recovery-codes'))->assertOk()->assertExactJson([]);
});

test('regenerating the recovery codes replaces all eight', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);
    $before = json_decode(decrypt($user->fresh()->two_factor_recovery_codes), true);

    $this->from(route('two-factor.show'))
        ->post(route('two-factor.regenerate-recovery-codes'))
        ->assertRedirect(route('two-factor.show'))
        ->assertSessionHas('status', 'recovery-codes-generated');

    $after = json_decode(decrypt($user->fresh()->two_factor_recovery_codes), true);

    expect($after)->toHaveCount(8)
        ->and(array_intersect($before, $after))->toBeEmpty();
});

test('regenerating the recovery codes answers JSON requests with an empty 200', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);

    $this->postJson(route('two-factor.regenerate-recovery-codes'))->assertOk();
});

test('disabling two-factor clears the secret, the codes and the confirmation', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);
    $this->postJson(route('two-factor.confirm'), ['code' => currentTwoFactorCode($user)])->assertOk();

    $this->from(route('two-factor.show'))
        ->delete(route('two-factor.disable'))
        ->assertRedirect(route('two-factor.show'))
        ->assertSessionHas('status', 'two-factor-authentication-disabled');

    $user->refresh();

    expect($user->two_factor_secret)->toBeNull()
        ->and($user->two_factor_recovery_codes)->toBeNull()
        ->and($user->two_factor_confirmed_at)->toBeNull();
});

test('disabling two-factor answers JSON requests with an empty 200', function () {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);

    $this->deleteJson(route('two-factor.disable'))->assertOk();

    expect($user->fresh()->two_factor_secret)->toBeNull();
});

test('logging in with two-factor on lands on the challenge page', function () {
    $user = User::factory()->create();

    $this->post(route('login.store'), ['email' => $user->email, 'password' => 'password'])
        ->assertRedirect(route('two-factor.login'));

    $this->assertGuest();

    $this->get(route('two-factor.login'))
        ->assertOk()
        ->assertInertia(fn (Assert $page) => $page->component('auth/two-factor-challenge'));
});

test('the challenge page sends a visitor who has not logged in back to the login form', function () {
    $this->get(route('two-factor.login'))->assertRedirect(route('login'));
});

test('the challenge page is not for a signed-in user', function () {
    $this->actingAs(User::factory()->create())
        ->get(route('two-factor.login'))
        ->assertRedirect(route('dashboard'));
});

test('the challenge logs the user in with a valid code or a recovery code, which is then used up', function (bool $useRecoveryCode) {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);
    $this->postJson(route('two-factor.confirm'), ['code' => currentTwoFactorCode($user)])->assertOk();
    $recoveryCode = json_decode(decrypt($user->fresh()->two_factor_recovery_codes), true)[0];
    $this->post(route('logout'));

    $this->post(route('login.store'), ['email' => $user->email, 'password' => 'password'])
        ->assertRedirect(route('two-factor.login'));

    $this->post(route('two-factor.login.store'), $useRecoveryCode ? ['recovery_code' => $recoveryCode] : ['code' => nextTwoFactorCode($user)])
        ->assertRedirect(route('dashboard', absolute: false));

    $this->getJson(route('password.confirmation'))->assertOk();

    expect(in_array($recoveryCode, json_decode(decrypt($user->fresh()->two_factor_recovery_codes), true), true))->toBe(! $useRecoveryCode);
})->with(['a code' => [false], 'a recovery code' => [true]]);

test('the challenge refuses a wrong code', function (array $payload, string $field) {
    $user = User::factory()->withoutTwoFactor()->create();

    enableTwoFactorOverHttp($user);
    $this->postJson(route('two-factor.confirm'), ['code' => currentTwoFactorCode($user)])->assertOk();
    $this->post(route('logout'));

    $this->post(route('login.store'), ['email' => $user->email, 'password' => 'password']);

    $this->from(route('two-factor.login'))
        ->post(route('two-factor.login.store'), $payload)
        ->assertRedirect(route('two-factor.login'))
        ->assertSessionHasErrors($field);

    $this->getJson(route('password.confirmation'))->assertUnauthorized();
})->with([
    'wrong code' => [['code' => '000000'], 'code'],
    'wrong recovery code' => [['recovery_code' => 'not-a-code'], 'recovery_code'],
]);

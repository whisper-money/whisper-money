<?php

use App\Models\User;
use Illuminate\Testing\TestResponse;
use Laravel\Passport\Passport;

/*
 * What the consent screen's two buttons post to Passport: approve
 * (`POST /oauth/authorize`) and deny (`DELETE /oauth/authorize`), plus the
 * transient-token refresh Passport registers next to them.
 */

/**
 * The single-use token a consent screen echoes back in its form.
 */
function consentAuthToken(TestResponse $consent): string
{
    preg_match('/name="auth_token" value="([^"]+)"/', $consent->getContent(), $matches);

    return $matches[1] ?? throw new RuntimeException('The consent screen has no auth_token.');
}

test('approving the consent screen sends the client a code and the state', function () {
    $user = User::factory()->create();
    $client = oauthClient();
    [, $challenge] = pkcePair();

    $consent = requestOAuthConsent($user, $client, ['mcp:use'], $challenge)->assertOk();

    $response = approveOAuthConsent($user, $client, $consent)->assertRedirect();

    expect($response->headers->get('Location'))->toStartWith(CLAUDE_CALLBACK.'?')
        ->and(oauthRedirectQuery($response))->toHaveKeys(['code', 'state'])
        ->and(oauthRedirectQuery($response)['state'])->toBe('state-token');
});

test('denying the consent screen sends the client access_denied and the state, and no code', function () {
    $user = User::factory()->create();
    $client = oauthClient();
    [, $challenge] = pkcePair();

    $consent = requestOAuthConsent($user, $client, ['mcp:use'], $challenge)->assertOk();

    $response = $this->actingAs($user)->delete('/oauth/authorize', [
        'auth_token' => consentAuthToken($consent),
        'client_id' => $client->id,
        'state' => 'state-token',
    ])->assertRedirect();

    expect($response->headers->get('Location'))->toStartWith(CLAUDE_CALLBACK.'?')
        ->and(oauthRedirectQuery($response))
        ->toMatchArray(['error' => 'access_denied', 'state' => 'state-token'])
        ->not->toHaveKey('code');

    expect(Passport::authCode()->newQuery()->count())->toBe(0);
});

test('a consent decision without a pending authorization request is refused', function (string $method) {
    $this->actingAs(User::factory()->create())
        ->call($method, '/oauth/authorize', ['auth_token' => 'not-a-token', 'state' => 'state-token'])
        ->assertForbidden();
})->with(['POST', 'DELETE']);

test('a consent decision with the wrong auth token is refused and drops the pending request', function (string $method) {
    $user = User::factory()->create();
    $client = oauthClient();
    [, $challenge] = pkcePair();

    $consent = requestOAuthConsent($user, $client, ['mcp:use'], $challenge)->assertOk();

    $this->actingAs($user)
        ->call($method, '/oauth/authorize', ['auth_token' => 'not-the-token', 'client_id' => $client->id, 'state' => 'state-token'])
        ->assertForbidden();

    $this->call($method, '/oauth/authorize', ['auth_token' => consentAuthToken($consent), 'client_id' => $client->id, 'state' => 'state-token'])
        ->assertForbidden();
})->with(['POST', 'DELETE']);

test('a consent decision needs a signed-in user', function (string $method) {
    $this->call($method, '/oauth/authorize', ['auth_token' => 'token'])->assertRedirect(route('register'));
})->with(['POST', 'DELETE']);

test('refreshing the transient token sets a fresh laravel_token cookie', function () {
    $response = $this->actingAs(User::factory()->create())
        ->post('/oauth/token/refresh')
        ->assertOk()
        ->assertSeeText('Refreshed.')
        ->assertCookie(Passport::cookie());

    $cookie = collect($response->headers->getCookies())->firstWhere(fn ($cookie) => $cookie->getName() === Passport::cookie());

    expect($cookie->isHttpOnly())->toBeTrue()
        ->and($cookie->getExpiresTime())->toBeGreaterThan(now()->getTimestamp());
});

test('refreshing the transient token needs a signed-in user', function () {
    $this->post('/oauth/token/refresh')->assertRedirect(route('register'));
    $this->postJson('/oauth/token/refresh')->assertUnauthorized();
});

<?php

use App\Models\User;

use function Pest\Laravel\actingAs;

/**
 * Creating and rotating a personal access token requires password
 * confirmation, the same on the API and the MCP screens. Revoking does not.
 */
dataset('token surfaces', [
    'API' => ['api-tokens', ['api:read'], 'api_token'],
    'MCP' => ['mcp.tokens', ['mcp:read'], 'mcp_token'],
]);

dataset('refused passwords', [
    'missing' => [[]],
    'empty' => [['password' => '']],
    'wrong' => [['password' => 'wrong-password']],
]);

it('refuses to create a token without the current password', function (string $routes, array $abilities, string $flash, array $payload) {
    $user = User::factory()->create();

    actingAs($user)
        ->post(route("{$routes}.store"), ['name' => 'Script', 'scope' => 'read', ...$payload])
        ->assertSessionHasErrors('password')
        ->assertSessionMissing($flash);

    expect($user->tokens()->count())->toBe(0);
})->with('token surfaces')->with('refused passwords');

it('creates a token with the current password', function (string $routes, array $abilities, string $flash) {
    $user = User::factory()->create();

    actingAs($user)
        ->post(route("{$routes}.store"), ['name' => 'Script', 'scope' => 'read', 'password' => 'password'])
        ->assertSessionHasNoErrors()
        ->assertSessionHas($flash);

    expect($user->tokens()->sole()->abilities)->toBe($abilities);
})->with('token surfaces');

it('refuses to rotate a token without the current password', function (string $routes, array $abilities, string $flash, array $payload) {
    $user = User::factory()->create();
    $token = $user->createToken('Script', $abilities)->accessToken;

    actingAs($user)
        ->post(route("{$routes}.rotate", $token->id), $payload)
        ->assertSessionHasErrors('password')
        ->assertSessionMissing($flash);

    expect($user->tokens()->sole()->is($token))->toBeTrue();
})->with('token surfaces')->with('refused passwords');

it('rotates a token with the current password', function (string $routes, array $abilities, string $flash) {
    $user = User::factory()->create();
    $token = $user->createToken('Script', $abilities)->accessToken;

    actingAs($user)
        ->post(route("{$routes}.rotate", $token->id), ['password' => 'password'])
        ->assertSessionHasNoErrors()
        ->assertSessionHas($flash);

    expect($user->tokens()->sole()->is($token))->toBeFalse();
})->with('token surfaces');

it('revokes a token without asking for the password', function (string $routes, array $abilities) {
    $user = User::factory()->create();
    $token = $user->createToken('Script', $abilities)->accessToken;

    actingAs($user)
        ->delete(route("{$routes}.destroy", $token->id))
        ->assertSessionHasNoErrors();

    expect($user->tokens()->count())->toBe(0);
})->with('token surfaces');

it('throttles password attempts after six a minute', function (string $routes) {
    // Frozen: on a slow runner the seven hashed attempts cross a second, and
    // the lockout would read 59 seconds instead of 60.
    $this->freezeTime();
    $user = User::factory()->create();

    foreach (range(1, 6) as $attempt) {
        actingAs($user)
            ->post(route("{$routes}.store"), ['name' => 'Script', 'scope' => 'read', 'password' => 'wrong-password'])
            ->assertSessionHasErrors('password');
    }

    actingAs($user)
        ->post(route("{$routes}.store"), ['name' => 'Script', 'scope' => 'read', 'password' => 'password'])
        ->assertRedirect()
        ->assertSessionHasErrors(['password' => 'Too many attempts. Try again in 60 seconds.']);

    expect($user->tokens()->count())->toBe(0);
})->with([
    'API' => ['api-tokens'],
    'MCP' => ['mcp.tokens'],
]);

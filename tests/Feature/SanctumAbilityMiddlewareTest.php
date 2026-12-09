<?php

use App\Models\User;
use Illuminate\Support\Facades\Route;

use function Pest\Laravel\withHeaders;

/*
 * The `ability` middleware alias (Sanctum's CheckForAnyAbility): a token
 * passes when it carries any one of the listed abilities. No route uses it
 * today (`/mcp` uses `abilities`, which needs all of them), so the test
 * mounts a throwaway route behind it.
 */

beforeEach(function () {
    Route::middleware(['auth:sanctum', 'ability:api:read,mcp:read'])
        ->get('/ability-alias-probe', fn () => response()->json(['ok' => true]));
});

test('a token with any one of the listed abilities passes', function (array $abilities) {
    $token = User::factory()->create()->createToken('test', $abilities)->plainTextToken;

    withHeaders(['Authorization' => "Bearer {$token}"])
        ->getJson('/ability-alias-probe')
        ->assertOk()
        ->assertExactJson(['ok' => true]);
})->with([
    'the first' => [['api:read']],
    'the second' => [['mcp:read']],
    'a wildcard' => [['*']],
]);

test('a token with none of the listed abilities is refused', function () {
    $token = User::factory()->create()->createToken('test', ['api:write'])->plainTextToken;

    withHeaders(['Authorization' => "Bearer {$token}"])
        ->getJson('/ability-alias-probe')
        ->assertForbidden()
        ->assertJsonPath('message', 'Invalid ability provided.');
});

test('a signed-in session passes, as its transient token carries every ability', function () {
    $this->actingAs(User::factory()->create())
        ->getJson('/ability-alias-probe')
        ->assertOk();
});

test('a request without a token is unauthenticated', function () {
    $this->getJson('/ability-alias-probe')->assertUnauthorized();
});

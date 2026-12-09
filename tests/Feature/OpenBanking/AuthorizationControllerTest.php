<?php

use App\Contracts\BankingProviderInterface;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingSyncTrigger;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\Account;
use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Support\Facades\Exceptions;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Facades\Queue;

beforeEach(function () {
    config([
        'services.enablebanking.app_id' => 'test-app-id',
        'services.enablebanking.private_key_path' => '/tmp/fake-key.pem',
        'services.enablebanking.redirect_url' => 'https://example.com/callback',
    ]);
});

test('users can start bank authorization', function () {
    $user = User::factory()->onboarded()->create();
    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')
        ->once()
        ->andReturn([
            'url' => 'https://bank.example.com/authorize',
            'authorization_id' => 'auth-123',
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->postJson('/open-banking/authorize', [
        'aspsp_name' => 'Test Bank',
        'country' => 'ES',
    ]);

    $response->assertOk();
    $response->assertJsonStructure(['redirect_url', 'connection_id']);

    $this->assertDatabaseHas('banking_connections', [
        'user_id' => $user->id,
        'provider' => 'enablebanking',
        'aspsp_name' => 'Test Bank',
        'aspsp_country' => 'ES',
        'status' => BankingConnectionStatus::Pending->value,
    ]);
});

test('starting bank authorization stores a logo from a known logo host', function () {
    $user = User::factory()->onboarded()->create();
    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')->once()->andReturn([
        'url' => 'https://bank.example.com/authorize',
        'authorization_id' => 'auth-123',
    ]);
    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)->postJson('/open-banking/authorize', [
        'aspsp_name' => 'Abanca',
        'country' => 'ES',
        'logo' => 'https://enablebanking.com/brands/ES/Abanca/',
    ])->assertOk();

    expect(BankingConnection::query()->where('user_id', $user->id)->sole()->aspsp_logo)
        ->toBe('https://enablebanking.com/brands/ES/Abanca/');
});

test('starting bank authorization drops a logo from any other host', function () {
    $user = User::factory()->onboarded()->create();
    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')->once()->andReturn([
        'url' => 'https://bank.example.com/authorize',
        'authorization_id' => 'auth-123',
    ]);
    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)->postJson('/open-banking/authorize', [
        'aspsp_name' => 'Abanca',
        'country' => 'ES',
        'logo' => 'https://example.com/logo.png',
    ])->assertOk();

    expect(BankingConnection::query()->where('user_id', $user->id)->sole()->aspsp_logo)->toBeNull();
});

test('free tier users cannot start bank authorization when subscriptions are enabled', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->onboarded()->create();
    $response = $this->actingAs($user)->postJson('/open-banking/authorize', [
        'aspsp_name' => 'Test Bank',
        'country' => 'ES',
    ]);

    $response->assertStatus(402);
    $response->assertJson(['redirect' => route('subscribe')]);

    $this->assertDatabaseMissing('banking_connections', [
        'user_id' => $user->id,
    ]);
});

test('a subscriber can start bank authorization during onboarding', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->notOnboarded()->create();
    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_test_onboarding',
        'stripe_status' => 'active',
        'stripe_price' => 'price_test123',
    ]);
    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')
        ->once()
        ->andReturn([
            'url' => 'https://bank.example.com/authorize',
            'authorization_id' => 'auth-onboarding-123',
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->postJson('/open-banking/authorize', [
        'aspsp_name' => 'Test Bank',
        'country' => 'ES',
    ]);

    $response->assertOk();
    $response->assertJsonStructure(['redirect_url', 'connection_id']);

    $this->assertDatabaseHas('banking_connections', [
        'user_id' => $user->id,
        'provider' => 'enablebanking',
        'aspsp_name' => 'Test Bank',
        'aspsp_country' => 'ES',
        'status' => BankingConnectionStatus::Pending->value,
    ]);
});

/**
 * A connection costs us money with the provider from the moment it is
 * authorized, so onboarding is no longer an exception to the plan: the wizard
 * sells the plan at the gate in front of the bank picker, and this is the same
 * rule where it cannot be talked past. Which card the user signed up from stops
 * mattering — what they have does.
 */
test('an unsubscribed signup cannot start bank authorization during onboarding', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->notOnboarded()->create();

    $response = $this->actingAs($user)->postJson('/open-banking/authorize', [
        'aspsp_name' => 'Test Bank',
        'country' => 'ES',
    ]);

    $response->assertStatus(402);
    $response->assertJson(['redirect' => route('subscribe')]);

    $this->assertDatabaseMissing('banking_connections', [
        'user_id' => $user->id,
    ]);
});

test('subscribed users can start bank authorization when subscriptions are enabled', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->onboarded()->create();
    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_test_auth',
        'stripe_status' => 'active',
        'stripe_price' => 'price_test123',
    ]);
    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')
        ->once()
        ->andReturn([
            'url' => 'https://bank.example.com/authorize',
            'authorization_id' => 'auth-456',
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->postJson('/open-banking/authorize', [
        'aspsp_name' => 'Test Bank',
        'country' => 'ES',
    ]);

    $response->assertOk();
    $response->assertJsonStructure(['redirect_url', 'connection_id']);
});

test('authorization requires aspsp_name and country', function () {
    $user = User::factory()->onboarded()->create();
    $response = $this->actingAs($user)->postJson('/open-banking/authorize', []);

    $response->assertUnprocessable();
    $response->assertJsonValidationErrors(['aspsp_name', 'country']);
});

test('callback with error redirects with error message and deletes pending connection', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'state_token' => 'state-token-denied',
    ]);

    $response = $this->actingAs($user)
        ->get('/open-banking/callback?error=access_denied&error_description=User+denied+access&state=state-token-denied');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'User denied access');

    $connection->refresh();
    expect($connection->trashed())->toBeTrue();
});

test('callback with error during onboarding redirects to the accounts step', function () {
    $user = User::factory()->notOnboarded()->create();
    Account::factory()->create(['user_id' => $user->id]);
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'state_token' => 'state-token-onboarding-denied',
    ]);

    $response = $this->actingAs($user)
        ->get('/open-banking/callback?error=access_denied&error_description=User+denied+access&state=state-token-onboarding-denied');

    // The bank travels back on the URL because the row that knew which bank it
    // was has just been deleted, and the hub's failure screen names it.
    $response->assertRedirect(route('onboarding', [
        'step' => 'create-account',
        'connect_error' => $connection->aspsp_name,
        'connect_country' => $connection->aspsp_country,
    ]));
    $response->assertSessionHas('error', 'User denied access');

    $connection->refresh();
    expect($connection->trashed())->toBeTrue();
});

test('callback with error during reconnect preserves existing connection', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'ING',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-reconnect-denied',
    ]);

    Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
    ]);

    $response = $this->actingAs($user)
        ->get('/open-banking/callback?error=access_denied&error_description=User+denied+access&state=state-token-reconnect-denied');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'User denied access');

    $connection->refresh();
    expect($connection->trashed())->toBeFalse();
    expect($connection->status)->toBe(BankingConnectionStatus::Error);
    expect($connection->error_message)->toBe('User denied access');
});

test('callback with error during an early renewal leaves the working connection alone', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'status' => BankingConnectionStatus::Active,
        'valid_until' => now()->addDays(3),
        'state_token' => 'state-token-renewal-abandoned',
    ]);

    Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
    ]);

    $response = $this->actingAs($user)
        ->get('/open-banking/callback?error=access_denied&error_description=User+denied+access&state=state-token-renewal-abandoned');

    $response->assertSessionHas('error', 'User denied access');

    // The consent it already holds is untouched, so backing out of the bank's
    // screen must not cost the user a connection that syncs fine.
    $connection->refresh();
    expect($connection->trashed())->toBeFalse();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
    expect($connection->error_message)->toBeNull();
});

test('callback with error and nothing pending still reports the error', function () {
    $user = User::factory()->onboarded()->create();

    $response = $this->actingAs($user)
        ->get('/open-banking/callback?error=access_denied&error_description=User+denied+access');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'User denied access');
});

test('callback with error and no description falls back to a generic message', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'state_token' => 'state-token-no-description',
    ]);

    $response = $this->actingAs($user)->get('/open-banking/callback?error=access_denied&state=state-token-no-description');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'Authorization was denied or cancelled.');

    expect(BankingConnection::find($connection->id))->toBeNull();
});

test('callback does not blame the user when the bank fails the authorization', function (string $errorCode) {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'state_token' => "state-token-{$errorCode}",
    ]);

    $response = $this->actingAs($user)->get("/open-banking/callback?error={$errorCode}&state=state-token-{$errorCode}");

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'We could not complete the connection with your bank. Please try again later.');

    expect(BankingConnection::find($connection->id))->toBeNull();
})->with(['server_error', 'invalid_request', 'invalid_client']);

test('callback ignores the provider description unless the user denied the consent', function () {
    $user = User::factory()->onboarded()->create();
    BankingConnection::factory()->pending()->create(['user_id' => $user->id]);

    // Real invalid_client description from production: prose addressed to us
    // rather than to the user, and in a language we never asked for.
    $response = $this->actingAs($user)->get(
        '/open-banking/callback?error=invalid_client&error_description=Alg%C3%BAn+reto+es+err%C3%B3neo.+SOLUCION%3A+Debe+reintentar+el+flujo.'
    );

    $response->assertSessionHas('error', 'We could not complete the connection with your bank. Please try again later.');
});

test('callback stores the bank failure on a reconnect instead of blaming the user', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'state_token' => 'state-token-reconnect-failure',
    ]);
    Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
    ]);

    $response = $this->actingAs($user)->get('/open-banking/callback?error=server_error&state=state-token-reconnect-failure');

    $response->assertSessionHas('error', 'We could not complete the connection with your bank. Please try again later.');

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Error)
        ->and($connection->error_message)->toBe('We could not complete the connection with your bank. Please try again later.');
});

test('callback logs the bank behind an authorization error', function () {
    Log::spy();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Banco Mediolanum',
        'state_token' => 'state-token-logged',
    ]);

    $this->actingAs($user)->get('/open-banking/callback?error=server_error&state=state-token-logged');

    Log::shouldHaveReceived('warning')
        ->once()
        ->withArgs(fn (string $message, array $context) => $message === 'EnableBanking authorization error'
            && $context['error'] === 'server_error'
            && $context['aspsp_name'] === 'Banco Mediolanum'
            && $context['connection_id'] === $connection->id);
});

test('callback without code redirects with error', function () {
    $user = User::factory()->onboarded()->create();
    $response = $this->actingAs($user)->get('/open-banking/callback');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error');
});

test('callback rejects a non-string authorization code instead of failing', function () {
    $user = User::factory()->onboarded()->create();

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldNotReceive('createSession');

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->get('/open-banking/callback?code[]=abc');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'No authorization code received.');
});

test('callback clears the state token when the session exchange fails', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Test Bank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-fails',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andThrow(new RuntimeException('Provider is unreachable'));

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)
        ->get('/open-banking/callback?code=test-code&state=state-token-fails');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'Failed to connect to your bank. Please try again.');

    // A state token left behind would be matched by a later callback for another bank.
    $connection->refresh();
    expect($connection->state_token)->toBeNull();
    expect($connection->status)->toBe(BankingConnectionStatus::Pending);
});

test('callback with valid code stores pending accounts and redirects to mapping', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Test Bank',
        'aspsp_country' => 'ES',
    ]);

    $accounts = [
        [
            'uid' => 'ext-account-1',
            'currency' => 'EUR',
            'name' => 'My Checking Account',
            'account_id' => ['iban' => 'ES1234567890123456789012'],
        ],
    ];

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'session-123',
            'accounts' => $accounts,
            'aspsp' => ['name' => 'Test Bank', 'country' => 'ES'],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    $response->assertRedirect(route('open-banking.map-accounts', $connection));

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::AwaitingMapping);
    expect($connection->session_id)->toBe('session-123');
    expect($connection->pending_accounts_data)->toEqual($accounts);

    $this->assertDatabaseMissing('accounts', [
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
    ]);

    Queue::assertNothingPushed();
});

test('callback during onboarding redirects a logged-in user directly to the connections step', function () {
    Queue::fake();

    $user = User::factory()->notOnboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Test Bank',
        'aspsp_country' => 'ES',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'session-onboarding',
            'accounts' => [
                [
                    'uid' => 'ext-account-1',
                    'currency' => 'EUR',
                    'name' => 'My Checking Account',
                    'account_id' => ['iban' => 'ES1234567890123456789012'],
                ],
            ],
            'aspsp' => ['name' => 'Test Bank', 'country' => 'ES'],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    $response->assertRedirect(route('onboarding', ['step' => 'create-account']));

    $this->assertDatabaseHas('accounts', [
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
    ]);
});

// Open banking hands back whatever the bank has, and a first picture muddied by
// a joint account or a card nobody uses is hard to undo later. More than one
// account is therefore a question, and the hub is where it gets asked.
test('callback during onboarding leaves a multi-account bank for the user to choose from', function () {
    Queue::fake();

    $user = User::factory()->notOnboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Test Bank',
        'aspsp_country' => 'ES',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'session-onboarding-many',
            'accounts' => [
                [
                    'uid' => 'ext-account-1',
                    'currency' => 'EUR',
                    'name' => 'Cuenta Nomina',
                    'account_id' => ['iban' => 'ES1234567890123456789012'],
                ],
                [
                    'uid' => 'ext-account-2',
                    'currency' => 'EUR',
                    'name' => 'Cuenta Comunidad',
                    'account_id' => ['iban' => 'ES9876543210987654321098'],
                ],
            ],
            'aspsp' => ['name' => 'Test Bank', 'country' => 'ES'],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)
        ->get('/open-banking/callback?code=test-code')
        ->assertRedirect(route('onboarding', ['step' => 'create-account']));

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::AwaitingMapping);
    expect($connection->pending_accounts_data)->toHaveCount(2);

    $this->assertDatabaseMissing('accounts', [
        'banking_connection_id' => $connection->id,
    ]);

    // Nothing to sync until the user has said what they want synced.
    Queue::assertNotPushed(SyncBankingConnectionJob::class);
});

// Reauthorize tests

test('reauthorize returns 403 when user does not own the connection', function () {
    $owner = User::factory()->onboarded()->create();
    $other = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->error()->create([
        'user_id' => $owner->id,
    ]);

    $response = $this->actingAs($other)->postJson("/open-banking/connections/{$connection->id}/reauthorize");

    $response->assertForbidden();
});

test('reauthorize returns 422 for non-EnableBanking connections', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->indexaCapital()->error()->create([
        'user_id' => $user->id,
    ]);

    $response = $this->actingAs($user)->postJson("/open-banking/connections/{$connection->id}/reauthorize");

    $response->assertUnprocessable();
    $response->assertJson(['error' => 'Only EnableBanking connections can be re-authorized.']);
});

test('reauthorize returns 422 for connections that are neither active, errored nor expired', function (BankingConnectionStatus $status) {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'status' => $status,
        'valid_until' => now()->addDays(90),
    ]);

    $response = $this->actingAs($user)->postJson("/open-banking/connections/{$connection->id}/reauthorize");

    $response->assertUnprocessable();
    $response->assertJson(['error' => 'Only active, error, expired or unfinished reconnects can be re-authorized.']);
})->with([
    BankingConnectionStatus::Pending,
    BankingConnectionStatus::AwaitingMapping,
    BankingConnectionStatus::Revoked,
]);

test('reauthorize renews a healthy active connection so the consent never lapses', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'status' => BankingConnectionStatus::Active,
        'valid_until' => now()->addDays(3),
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')
        ->once()
        ->andReturn([
            'url' => 'https://bank.example.com/reauthorize',
            'authorization_id' => 'renewed-auth-id',
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->postJson("/open-banking/connections/{$connection->id}/reauthorize");

    $response->assertOk();
    $response->assertJson(['redirect_url' => 'https://bank.example.com/reauthorize']);

    // Active throughout, so syncing carries on with the consent it still has
    // while the user is off at their bank.
    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
    expect($connection->authorization_id)->toBe('renewed-auth-id');
});

test('reauthorize starts new authorization and sets connection to pending for error connections', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->error()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'error_message' => 'Authentication failed. Your credentials may have expired or been revoked.',
    ]);

    $originalAuthorizationId = $connection->authorization_id;

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')
        ->with('CaixaBank', 'ES', config('services.enablebanking.redirect_url'), Mockery::type('string'))
        ->once()
        ->andReturn([
            'url' => 'https://bank.example.com/reauthorize',
            'authorization_id' => 'new-auth-id-456',
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->postJson("/open-banking/connections/{$connection->id}/reauthorize");

    $response->assertOk();
    $response->assertJsonStructure(['redirect_url', 'connection_id']);
    $response->assertJson([
        'redirect_url' => 'https://bank.example.com/reauthorize',
        'connection_id' => $connection->id,
    ]);

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Pending);
    expect($connection->authorization_id)->toBe('new-auth-id-456');
    expect($connection->authorization_id)->not->toBe($originalAuthorizationId);
    expect($connection->error_message)->toBeNull();
});

test('reauthorize restarts a re-authorization the user abandoned at the bank', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create(['user_id' => $user->id]);
    Account::factory()->connected()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')
        ->once()
        ->andReturn([
            'url' => 'https://bank.example.com/reauthorize',
            'authorization_id' => 'restarted-auth-id',
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->postJson("/open-banking/connections/{$connection->id}/reauthorize");

    $response->assertOk();
    $response->assertJson(['redirect_url' => 'https://bank.example.com/reauthorize']);

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Pending);
    expect($connection->authorization_id)->toBe('restarted-auth-id');
});

test('reauthorize starts new authorization for expired connections', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->expired()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Santander',
        'aspsp_country' => 'ES',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')
        ->once()
        ->andReturn([
            'url' => 'https://bank.example.com/reauthorize',
            'authorization_id' => 'new-auth-id-789',
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->postJson("/open-banking/connections/{$connection->id}/reauthorize");

    $response->assertOk();

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Pending);
    expect($connection->authorization_id)->toBe('new-auth-id-789');
});

test('reconnect link redirects expired connections to bank authorization', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->expired()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Santander',
        'aspsp_country' => 'ES',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')
        ->with('Santander', 'ES', config('services.enablebanking.redirect_url'), Mockery::type('string'))
        ->once()
        ->andReturn([
            'url' => 'https://bank.example.com/reauthorize',
            'authorization_id' => 'new-auth-id-987',
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->get(route('open-banking.reconnect', $connection));

    $response->assertRedirect('https://bank.example.com/reauthorize');

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Pending);
    expect($connection->authorization_id)->toBe('new-auth-id-987');
});

test('free tier users cannot reauthorize after onboarding when subscriptions are enabled', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->error()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'error_message' => 'Authentication failed. Your credentials may have expired or been revoked.',
    ]);

    $response = $this->actingAs($user)->postJson("/open-banking/connections/{$connection->id}/reauthorize");

    $response->assertStatus(402);
    $response->assertJson(['redirect' => route('subscribe')]);
});

// Reconnect callback tests

test('callback with existing accounts updates session without creating new accounts', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'last_synced_at' => now()->subWeek(),
    ]);

    Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'existing-ext-account-1',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'new-session-456',
            'accounts' => [
                [
                    'uid' => 'existing-ext-account-1',
                    'currency' => 'EUR',
                    'name' => 'CaixaBank Account',
                    'account_id' => ['iban' => 'ES1234567890123456789012'],
                ],
            ],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('success', 'Bank account reconnected successfully.');

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
    expect($connection->session_id)->toBe('new-session-456');
    expect($connection->error_message)->toBeNull();

    // No duplicate accounts should have been created
    $this->assertDatabaseCount('accounts', 1);

    Queue::assertPushed(SyncBankingConnectionJob::class);
});

test('an early renewal pushes the consent window out without the connection ever breaking', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'status' => BankingConnectionStatus::Active,
        'valid_until' => now()->addDays(3),
        'state_token' => 'state-token-early-renewal',
    ]);

    Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'ext-account-renewed',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'renewed-session',
            'accounts' => [
                [
                    'uid' => 'ext-account-renewed',
                    'currency' => 'EUR',
                    'name' => 'Renewed Account',
                    'account_id' => ['iban' => 'ES1234567890123456789012'],
                ],
            ],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)
        ->get('/open-banking/callback?code=test-code&state=state-token-early-renewal');

    $response->assertSessionHas('success', 'Bank account reconnected successfully.');

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
    expect($connection->session_id)->toBe('renewed-session');
    expect($connection->valid_until->isAfter(now()->addDays(80)))->toBeTrue();
    expect($connection->isExpiringSoon())->toBeFalse();

    Queue::assertPushed(SyncBankingConnectionJob::class);
});

test('callback with existing accounts skips mapping on reconnect', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
    ]);

    Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'existing-ext-account-1',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->once()
        ->andReturn([
            'session_id' => 'new-session-789',
            'accounts' => [],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    // Must redirect to connections page, NOT to the account-mapping route
    $response->assertRedirect(route('settings.connections.index'));

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);

    Queue::assertPushed(SyncBankingConnectionJob::class);
});

test('callback matches the pending reconnect by institution when multiple reconnects are open', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $bbvaConnection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'BBVA',
        'aspsp_country' => 'ES',
        'created_at' => now()->subHours(2),
    ]);
    $ingConnection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'ING',
        'aspsp_country' => 'ES',
        'created_at' => now()->subHour(),
    ]);

    $bbvaAccount = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $bbvaConnection->id,
        'external_account_id' => 'old-bbva-uid',
        'iban' => 'ES0000000000000000008058',
    ]);
    $ingAccount = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $ingConnection->id,
        'external_account_id' => 'old-ing-uid',
        'iban' => 'ES0000000000000000001111',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->once()
        ->andReturn([
            'session_id' => 'new-bbva-session',
            'accounts' => [
                [
                    'uid' => 'new-bbva-uid',
                    'currency' => 'EUR',
                    'name' => 'BBVA Account',
                    'account_id' => ['iban' => 'ES0000000000000000008058'],
                ],
            ],
            'aspsp' => ['name' => 'BBVA', 'country' => 'ES'],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    $response->assertRedirect(route('settings.connections.index'));

    expect($bbvaConnection->refresh()->status)->toBe(BankingConnectionStatus::Active);
    expect($bbvaConnection->session_id)->toBe('new-bbva-session');
    expect($bbvaAccount->refresh()->external_account_id)->toBe('new-bbva-uid');
    expect($ingConnection->refresh()->status)->toBe(BankingConnectionStatus::Pending);
    expect($ingConnection->session_id)->toBeNull();
    expect($ingAccount->refresh()->external_account_id)->toBe('old-ing-uid');

    Queue::assertPushed(SyncBankingConnectionJob::class, fn (SyncBankingConnectionJob $job): bool => $job->bankingConnection->id === $bbvaConnection->id);
});

// refreshAccountIds tests

test('reconnect callback updates external_account_id when enable banking issues new account uids', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
    ]);

    $account = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'old-uid-1',
        'iban' => 'ES1234567890123456789012',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'new-session-abc',
            'accounts' => [
                [
                    'uid' => 'new-uid-1',
                    'currency' => 'EUR',
                    'name' => 'CaixaBank Account',
                    'account_id' => ['iban' => 'ES1234567890123456789012'],
                ],
            ],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    $account->refresh();
    expect($account->external_account_id)->toBe('new-uid-1');
    expect($account->iban)->toBe('ES1234567890123456789012');
});

test('reconnect callback matches accounts by iban before falling back to position', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
    ]);

    // Two accounts; create them in reverse IBAN order to confirm positional matching
    // would produce wrong results, while IBAN matching produces correct results.
    $accountA = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'old-uid-a',
        'iban' => 'ES0000000000000000000001',
        'created_at' => now()->subMinutes(2),
    ]);

    $accountB = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'old-uid-b',
        'iban' => 'ES0000000000000000000002',
        'created_at' => now()->subMinutes(1),
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->once()
        ->andReturn([
            'session_id' => 'new-session-abc',
            // Enable Banking returns accounts in a different order this time
            'accounts' => [
                [
                    'uid' => 'new-uid-b',
                    'currency' => 'EUR',
                    'name' => 'Account B',
                    'account_id' => ['iban' => 'ES0000000000000000000002'],
                ],
                [
                    'uid' => 'new-uid-a',
                    'currency' => 'EUR',
                    'name' => 'Account A',
                    'account_id' => ['iban' => 'ES0000000000000000000001'],
                ],
            ],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    expect($accountA->refresh()->external_account_id)->toBe('new-uid-a');
    expect($accountB->refresh()->external_account_id)->toBe('new-uid-b');
});

test('reconnect callback uses positional fallback for accounts without stored iban', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
    ]);

    $accountA = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'old-uid-a',
        'iban' => null, // legacy account without IBAN stored
        'created_at' => now()->subMinutes(2),
    ]);

    $accountB = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'old-uid-b',
        'iban' => null,
        'created_at' => now()->subMinutes(1),
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->once()
        ->andReturn([
            'session_id' => 'new-session-abc',
            'accounts' => [
                [
                    'uid' => 'new-uid-a',
                    'currency' => 'EUR',
                    'name' => 'Account A',
                    'account_id' => ['iban' => 'ES0000000000000000000001'],
                ],
                [
                    'uid' => 'new-uid-b',
                    'currency' => 'EUR',
                    'name' => 'Account B',
                    'account_id' => ['iban' => 'ES0000000000000000000002'],
                ],
            ],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    // Positional match: index 0 → accountA (oldest), index 1 → accountB
    expect($accountA->refresh()->external_account_id)->toBe('new-uid-a');
    expect($accountA->refresh()->iban)->toBe('ES0000000000000000000001'); // IBAN populated from new session
    expect($accountB->refresh()->external_account_id)->toBe('new-uid-b');
    expect($accountB->refresh()->iban)->toBe('ES0000000000000000000002');
});

test('reconnect callback unlinks an account the new session no longer returns', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
    ]);

    $kept = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'old-uid-kept',
        'iban' => 'ES0000000000000000000001',
        'created_at' => now()->subMinutes(2),
    ]);

    // No IBAN to match on and nothing left for the positional fallback.
    $dropped = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'old-uid-dropped',
        'iban' => null,
        'created_at' => now()->subMinutes(1),
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->once()
        ->andReturn([
            'session_id' => 'new-session-abc',
            'accounts' => [
                [
                    'uid' => 'new-uid-kept',
                    'currency' => 'EUR',
                    'name' => 'Account',
                    'account_id' => ['iban' => 'ES0000000000000000000001'],
                ],
            ],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    expect($connection->refresh()->status)->toBe(BankingConnectionStatus::Active);
    expect($kept->refresh()->external_account_id)->toBe('new-uid-kept');
    expect($dropped->refresh()->external_account_id)->toBeNull();
});

test('callback stores iban in pending accounts data', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Test Bank',
        'aspsp_country' => 'ES',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'session-new',
            'accounts' => [
                [
                    'uid' => 'ext-account-1',
                    'currency' => 'EUR',
                    'name' => 'My Account',
                    'account_id' => ['iban' => 'ES9999999999999999999999'],
                ],
            ],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    $connection->refresh();
    expect($connection->pending_accounts_data)->toHaveCount(1);
    expect($connection->pending_accounts_data[0]['account_id']['iban'])->toBe('ES9999999999999999999999');
});

// Authless callback via state token (iOS PWA returns to Safari without a session)

test('start authorization persists a state token and sends it to the provider', function () {
    $user = User::factory()->onboarded()->create();

    $capturedState = null;
    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('startAuthorization')
        ->once()
        ->withArgs(function (string $name, string $country, string $url, string $state) use (&$capturedState): bool {
            $capturedState = $state;

            return $name === 'Test Bank' && $country === 'ES' && $state !== '';
        })
        ->andReturn([
            'url' => 'https://bank.example.com/authorize',
            'authorization_id' => 'auth-state-1',
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)->postJson('/open-banking/authorize', [
        'aspsp_name' => 'Test Bank',
        'country' => 'ES',
    ])->assertOk();

    $connection = $user->bankingConnections()->first();
    expect($connection->state_token)->not->toBeEmpty();
    expect($connection->state_token)->toBe($capturedState);
});

test('callback finalizes the connection from the state token without an authenticated session', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-abc',
    ]);

    $accounts = [
        [
            'uid' => 'ext-account-1',
            'currency' => 'EUR',
            'name' => 'My Checking Account',
            'account_id' => ['iban' => 'ES1234567890123456789012'],
        ],
    ];

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'session-authless',
            'accounts' => $accounts,
            'aspsp' => ['name' => 'CaixaBank', 'country' => 'ES'],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    // No actingAs(): the PWA handed the redirect to Safari, which has no session.
    $response = $this->get('/open-banking/callback?code=test-code&state=state-token-abc');

    $response->assertOk();
    $response->assertInertia(fn ($page) => $page
        ->component('open-banking/connection-complete')
        ->where('status', 'success')
    );

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::AwaitingMapping);
    expect($connection->session_id)->toBe('session-authless');
    expect($connection->state_token)->toBeNull();
});

test('callback is refused when the signed-in user does not own the connection', function () {
    Log::spy();

    $owner = User::factory()->onboarded()->create();
    $other = User::factory()->onboarded()->create();

    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $owner->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-owner',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldNotReceive('createSession');
    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($other)->get('/open-banking/callback?code=test-code&state=state-token-owner');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'This bank connection was started from a different account. Sign in with that account and connect the bank again.');

    $connection->refresh();
    expect($connection->user_id)->toBe($owner->id);
    expect($connection->status)->toBe(BankingConnectionStatus::Pending);
    expect($connection->session_id)->toBeNull();
    expect($connection->state_token)->toBe('state-token-owner');
    expect($other->bankingConnections()->exists())->toBeFalse();

    Log::shouldHaveReceived('warning')
        ->with('EnableBanking callback does not belong to the signed-in user', Mockery::on(
            fn (array $context): bool => $context === [
                'connection_id' => $connection->id,
                'has_state' => true,
                'has_code' => true,
            ],
        ))
        ->once();
});

test('callback error is refused when the signed-in user does not own the connection', function () {
    $owner = User::factory()->onboarded()->create();
    $other = User::factory()->onboarded()->create();

    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $owner->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-owner-error',
    ]);

    $response = $this->actingAs($other)
        ->get('/open-banking/callback?error=access_denied&state=state-token-owner-error');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'This bank connection was started from a different account. Sign in with that account and connect the bank again.');

    expect(BankingConnection::withTrashed()->find($connection->id))
        ->not->toBeNull()
        ->trashed()->toBeFalse()
        ->status->toBe(BankingConnectionStatus::Pending);
});

test('callback refused for another user during onboarding does not name the bank', function () {
    $owner = User::factory()->onboarded()->create();
    $other = User::factory()->notOnboarded()->create();

    BankingConnection::factory()->pending()->create([
        'user_id' => $owner->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-owner-onboarding',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldNotReceive('createSession');
    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($other)
        ->get('/open-banking/callback?code=test-code&state=state-token-owner-onboarding');

    $response->assertRedirect(route('onboarding', ['step' => 'create-account']));
    $response->assertSessionHas('error');
});

test('callback with a state token still finalizes when the owner is signed in', function () {
    Queue::fake();

    $owner = User::factory()->onboarded()->create();

    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $owner->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-signed-in-owner',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'session-owner',
            'accounts' => [
                [
                    'uid' => 'ext-account-1',
                    'currency' => 'EUR',
                    'name' => 'Owner Account',
                    'account_id' => ['iban' => 'ES1234567890123456789012'],
                ],
            ],
            'aspsp' => ['name' => 'CaixaBank', 'country' => 'ES'],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($owner)->get('/open-banking/callback?code=test-code&state=state-token-signed-in-owner');

    $response->assertRedirect(route('open-banking.map-accounts', $connection));

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::AwaitingMapping);
    expect($connection->session_id)->toBe('session-owner');
    expect($connection->state_token)->toBeNull();
});

test('callback without a session or a resolvable state redirects to login', function () {
    $response = $this->get('/open-banking/callback?code=test-code&state=unknown-token');

    $response->assertRedirect(route('login'));
});

test('callback logs the callback it could not attribute to a user', function () {
    Log::spy();

    $this->get('/open-banking/callback?code=test-code&state=unknown-token');

    // Presence only: both the state token and the code are credentials, and
    // this branch is the one that made a dropped callback indistinguishable
    // from a callback the bank never sent.
    Log::shouldHaveReceived('warning')
        ->once()
        ->withArgs(fn (string $message, array $context) => $message === 'EnableBanking callback could not be attributed to a user'
            && $context === ['has_state' => true, 'has_code' => true]);
});

test('callback records which parameters were missing when it cannot attribute the callback', function () {
    Log::spy();

    $this->get('/open-banking/callback');

    Log::shouldHaveReceived('warning')
        ->once()
        ->withArgs(fn (string $message, array $context) => $context === ['has_state' => false, 'has_code' => false]);
});

test('callback renders the completion page on error without an authenticated session', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'state_token' => 'state-token-error',
    ]);

    // No actingAs(): the error came back to Safari, which has no session.
    $response = $this->get('/open-banking/callback?error=access_denied&error_description=Denied&state=state-token-error');

    $response->assertOk();
    $response->assertInertia(fn ($page) => $page
        ->component('open-banking/connection-complete')
        ->where('status', 'error')
        ->where('message', 'Denied')
    );

    expect($connection->fresh()->trashed())->toBeTrue();
});

// The iOS/PWA split-context race: the bank redirect leaves the installed app for
// Safari, and only one of the two contexts gets the return. The orphan cancels the
// authorization the other one is still completing.

test('a valid code restores the connection a cancelled callback deleted', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-race',
    ]);

    $accounts = [
        [
            'uid' => 'ext-account-1',
            'currency' => 'EUR',
            'name' => 'My Checking Account',
            'account_id' => ['iban' => 'ES1234567890123456789012'],
        ],
    ];

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'session-race',
            'accounts' => $accounts,
            'aspsp' => ['name' => 'CaixaBank', 'country' => 'ES'],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    // The orphaned context aborts the flow seconds after it started.
    $this->get('/open-banking/callback?error=access_denied&error_description=Cancelled+by+user&state=state-token-race');

    expect($connection->fresh()->trashed())->toBeTrue();

    // The context the user actually authorized in comes back with the code.
    $this->actingAs($user)
        ->get('/open-banking/callback?code=test-code&state=state-token-race')
        ->assertRedirect(route('open-banking.map-accounts', $connection));

    $connection->refresh();
    expect($connection->trashed())->toBeFalse();
    expect($connection->status)->toBe(BankingConnectionStatus::AwaitingMapping);
    expect($connection->session_id)->toBe('session-race');
    expect($connection->pending_accounts_data)->toEqual($accounts);
    expect($connection->state_token)->toBeNull();
});

test('a valid code completes a reconnect a cancelled callback marked as failed', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-race-reconnect',
    ]);

    Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'old-ext-account-1',
        'iban' => 'ES1234567890123456789012',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('test-code')
        ->once()
        ->andReturn([
            'session_id' => 'session-race-reconnect',
            'accounts' => [
                [
                    'uid' => 'new-ext-account-1',
                    'currency' => 'EUR',
                    'name' => 'My Checking Account',
                    'account_id' => ['iban' => 'ES1234567890123456789012'],
                ],
            ],
            'aspsp' => ['name' => 'CaixaBank', 'country' => 'ES'],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->get('/open-banking/callback?error=access_denied&error_description=Cancelled+by+user&state=state-token-race-reconnect');

    expect($connection->fresh()->status)->toBe(BankingConnectionStatus::Error);

    $this->actingAs($user)
        ->get('/open-banking/callback?code=test-code&state=state-token-race-reconnect')
        ->assertRedirect(route('settings.connections.index'));

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
    expect($connection->session_id)->toBe('session-race-reconnect');
    expect($connection->error_message)->toBeNull();
    expect($connection->state_token)->toBeNull();
    expect($connection->accounts()->first()->external_account_id)->toBe('new-ext-account-1');
});

test('a code the provider rejects leaves a deleted connection deleted', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-race-rejected',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->with('stale-code')
        ->once()
        ->andThrow(new RuntimeException('Invalid authorization code'));

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->get('/open-banking/callback?error=access_denied&error_description=Cancelled+by+user&state=state-token-race-rejected');

    $response = $this->actingAs($user)
        ->get('/open-banking/callback?code=stale-code&state=state-token-race-rejected');

    $response->assertSessionHas('error', 'Failed to connect to your bank. Please try again.');

    // Only a session the provider issued resurrects a connection, so this one
    // stays trashed and keeps counting as a failed authorization.
    $connection->refresh();
    expect($connection->trashed())->toBeTrue();
    expect($connection->status)->toBe(BankingConnectionStatus::Pending);
    expect($connection->state_token)->toBeNull();
});

test('an error with no resolvable state token deletes nothing', function () {
    $user = User::factory()->onboarded()->create();
    $unrelated = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'state_token' => 'state-token-unrelated',
    ]);

    $response = $this->actingAs($user)
        ->get('/open-banking/callback?error=access_denied&error_description=Cancelled+by+user');

    $response->assertRedirect(route('settings.connections.index'));
    $response->assertSessionHas('error', 'Cancelled by user');

    // The old fallback deleted the latest pending connection, which in production
    // was an attempt started an hour and a quarter earlier.
    expect($unrelated->fresh()->trashed())->toBeFalse();
});

test('reconnect hands back the full scheduled retry budget', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    // A connection parked by repeated auth failures: reconnecting is the only way
    // out, so it must not carry the count that parked it.
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'CaixaBank',
        'aspsp_country' => 'ES',
        'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES + 1,
    ]);

    Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'existing-ext-account-1',
    ]);

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->once()
        ->andReturn([
            'session_id' => 'new-session-789',
            'accounts' => [],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Active);
    expect($connection->consecutive_sync_failures)->toBe(0);
});

// Sibling connections to a bank that keeps one session per user

/**
 * @param  array<int, array{uid: string, iban: string}>  $accounts
 */
function mockSharedSession(array $accounts, string $sessionId = 'shared-session'): void
{
    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('createSession')
        ->once()
        ->andReturn([
            'session_id' => $sessionId,
            'accounts' => array_map(fn (array $account): array => [
                'uid' => $account['uid'],
                'currency' => 'EUR',
                'name' => 'Account',
                'account_id' => ['iban' => $account['iban']],
            ], $accounts),
            'aspsp' => ['name' => 'Joint Bank', 'country' => 'ES'],
            'access' => ['valid_until' => now()->addDays(90)->toIso8601String()],
        ]);

    app()->instance(BankingProviderInterface::class, $mockProvider);
}

/**
 * @param  array<string, mixed>  $attributes
 * @return array{0: BankingConnection, 1: Account}
 */
function connectionWithAccount(User $user, ?string $iban, array $attributes = []): array
{
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Joint Bank',
        'aspsp_country' => 'ES',
        ...$attributes,
    ]);

    $account = Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'old-uid-'.$connection->id,
        'iban' => $iban,
    ]);

    return [$connection, $account];
}

test('reconnecting a connection also repoints a same-bank sibling the new session covers', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    [$connection] = connectionWithAccount($user, 'ES0000000000000000000001', ['status' => BankingConnectionStatus::Pending]);
    [$sibling, $siblingAccount] = connectionWithAccount($user, 'ES0000000000000000000002', [
        'status' => BankingConnectionStatus::Expired,
        'session_id' => 'revoked-session',
        'error_message' => 'Session expired',
        'consecutive_sync_failures' => 3,
        'valid_until' => now()->subDay(),
    ]);

    mockSharedSession([
        ['uid' => 'new-uid-1', 'iban' => 'ES0000000000000000000001'],
        ['uid' => 'new-uid-2', 'iban' => 'ES0000000000000000000002'],
    ]);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code')
        ->assertRedirect(route('settings.connections.index'));

    $sibling->refresh();
    expect($sibling->session_id)->toBe('shared-session');
    expect($sibling->status)->toBe(BankingConnectionStatus::Active);
    expect($sibling->valid_until->isFuture())->toBeTrue();
    expect($sibling->error_message)->toBeNull();
    expect($sibling->consecutive_sync_failures)->toBe(0);
    expect($siblingAccount->refresh()->external_account_id)->toBe('new-uid-2');
    expect($connection->refresh()->session_id)->toBe('shared-session');

    Queue::assertPushed(SyncBankingConnectionJob::class, fn (SyncBankingConnectionJob $job): bool => $job->bankingConnection->is($sibling)
        && $job->trigger === BankingSyncTrigger::Reconnect);
    Queue::assertPushed(SyncBankingConnectionJob::class, fn (SyncBankingConnectionJob $job): bool => $job->bankingConnection->is($connection));
});

test('a same-bank sibling the new session does not cover is left untouched', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    connectionWithAccount($user, 'ES0000000000000000000001', ['status' => BankingConnectionStatus::Pending]);
    [$sibling, $siblingAccount] = connectionWithAccount($user, 'ES0000000000000000000002', ['session_id' => 'other-session']);

    mockSharedSession([['uid' => 'new-uid-1', 'iban' => 'ES0000000000000000000001']]);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    expect($sibling->refresh()->session_id)->toBe('other-session');
    expect($siblingAccount->refresh()->external_account_id)->toBe('old-uid-'.$sibling->id);
    Queue::assertNotPushed(SyncBankingConnectionJob::class, fn (SyncBankingConnectionJob $job): bool => $job->bankingConnection->is($sibling));
});

test('a sibling only partly covered by the new session is left untouched', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    connectionWithAccount($user, 'ES0000000000000000000001', ['status' => BankingConnectionStatus::Pending]);
    [$sibling, $coveredAccount] = connectionWithAccount($user, 'ES0000000000000000000002', ['session_id' => 'other-session']);
    Account::factory()->create([
        'user_id' => $user->id,
        'banking_connection_id' => $sibling->id,
        'iban' => 'ES0000000000000000000003',
    ]);

    mockSharedSession([
        ['uid' => 'new-uid-1', 'iban' => 'ES0000000000000000000001'],
        ['uid' => 'new-uid-2', 'iban' => 'ES0000000000000000000002'],
    ]);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    expect($sibling->refresh()->session_id)->toBe('other-session');
    expect($coveredAccount->refresh()->external_account_id)->toBe('old-uid-'.$sibling->id);
});

test('a connection to a different bank is never repointed even when an iban matches', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    connectionWithAccount($user, 'ES0000000000000000000001', ['status' => BankingConnectionStatus::Pending]);
    [$otherBank, $otherAccount] = connectionWithAccount($user, 'ES0000000000000000000002', [
        'aspsp_name' => 'Other Bank',
        'session_id' => 'other-session',
    ]);
    [$otherCountry] = connectionWithAccount($user, 'ES0000000000000000000002', [
        'aspsp_country' => 'PT',
        'session_id' => 'other-country-session',
    ]);

    mockSharedSession([
        ['uid' => 'new-uid-1', 'iban' => 'ES0000000000000000000001'],
        ['uid' => 'new-uid-2', 'iban' => 'ES0000000000000000000002'],
    ]);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    expect($otherBank->refresh()->session_id)->toBe('other-session');
    expect($otherAccount->refresh()->external_account_id)->toBe('old-uid-'.$otherBank->id);
    expect($otherCountry->refresh()->session_id)->toBe('other-country-session');
});

test('another user\'s connection to the same bank is never repointed', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    connectionWithAccount($user, 'ES0000000000000000000001', ['status' => BankingConnectionStatus::Pending]);
    [$strangerConnection] = connectionWithAccount(User::factory()->create(), 'ES0000000000000000000002', ['session_id' => 'stranger-session']);

    mockSharedSession([
        ['uid' => 'new-uid-1', 'iban' => 'ES0000000000000000000001'],
        ['uid' => 'new-uid-2', 'iban' => 'ES0000000000000000000002'],
    ]);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    expect($strangerConnection->refresh()->session_id)->toBe('stranger-session');
});

test('a sibling without stored ibans is never repointed by position', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    connectionWithAccount($user, 'ES0000000000000000000001', ['status' => BankingConnectionStatus::Pending]);
    [$sibling, $siblingAccount] = connectionWithAccount($user, null, [
        'status' => BankingConnectionStatus::Expired,
        'session_id' => 'revoked-session',
    ]);

    mockSharedSession([
        ['uid' => 'new-uid-1', 'iban' => 'ES0000000000000000000001'],
        ['uid' => 'new-uid-2', 'iban' => 'ES0000000000000000000002'],
    ]);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    $sibling->refresh();
    expect($sibling->session_id)->toBe('revoked-session');
    expect($sibling->status)->toBe(BankingConnectionStatus::Expired);
    expect($siblingAccount->refresh()->external_account_id)->toBe('old-uid-'.$sibling->id);
    expect($siblingAccount->iban)->toBeNull();
});

test('the first connection callback also repoints an existing same-bank sibling', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    [$sibling, $siblingAccount] = connectionWithAccount($user, 'ES0000000000000000000001', ['session_id' => 'soon-revoked-session']);
    $connection = BankingConnection::factory()->pending()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Joint Bank',
        'aspsp_country' => 'ES',
    ]);

    mockSharedSession([
        ['uid' => 'new-uid-1', 'iban' => 'ES0000000000000000000001'],
        ['uid' => 'new-uid-2', 'iban' => 'ES0000000000000000000002'],
    ]);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code')
        ->assertRedirect(route('open-banking.map-accounts', ['connection' => $connection]));

    expect($connection->refresh()->status)->toBe(BankingConnectionStatus::AwaitingMapping);
    expect($sibling->refresh()->session_id)->toBe('shared-session');
    expect($sibling->status)->toBe(BankingConnectionStatus::Active);
    expect($siblingAccount->refresh()->external_account_id)->toBe('new-uid-1');

    Queue::assertPushed(SyncBankingConnectionJob::class, fn (SyncBankingConnectionJob $job): bool => $job->bankingConnection->is($sibling)
        && $job->trigger === BankingSyncTrigger::Reconnect);
});

test('the reconnecting connection never takes a sibling\'s uid by position', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    [$connection, $legacyAccount] = connectionWithAccount($user, null, ['status' => BankingConnectionStatus::Pending]);
    [$sibling, $siblingAccount] = connectionWithAccount($user, 'ES0000000000000000000002', ['status' => BankingConnectionStatus::Expired]);

    // The sibling's account comes first, where the positional fallback would look.
    mockSharedSession([
        ['uid' => 'sibling-uid', 'iban' => 'ES0000000000000000000002'],
        ['uid' => 'own-uid', 'iban' => 'ES0000000000000000000001'],
    ]);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    expect($siblingAccount->refresh()->external_account_id)->toBe('sibling-uid');
    expect($legacyAccount->refresh()->external_account_id)->toBe('own-uid');
    expect($sibling->refresh()->status)->toBe(BankingConnectionStatus::Active);
});

test('an iban the session lists twice is no evidence for repointing a sibling', function () {
    Queue::fake();

    $user = User::factory()->onboarded()->create();
    connectionWithAccount($user, 'ES0000000000000000000001', ['status' => BankingConnectionStatus::Pending]);
    [$sibling, $siblingAccount] = connectionWithAccount($user, 'ES0000000000000000000002', ['session_id' => 'other-session']);

    mockSharedSession([
        ['uid' => 'new-uid-1', 'iban' => 'ES0000000000000000000001'],
        ['uid' => 'new-uid-eur', 'iban' => 'ES0000000000000000000002'],
        ['uid' => 'new-uid-usd', 'iban' => 'ES0000000000000000000002'],
    ]);

    $this->actingAs($user)->get('/open-banking/callback?code=test-code');

    expect($sibling->refresh()->session_id)->toBe('other-session');
    expect($siblingAccount->refresh()->external_account_id)->toBe('old-uid-'.$sibling->id);
});

dataset('enable banking outages', [
    'a timeout' => [fn () => fn () => Http::failedConnection()],
    'a 5xx' => [fn () => fn () => Http::response(['message' => 'Internal error'], 503)],
]);

test('a provider outage answers bank authorization with a 503 and creates no connection', function (Closure $outage) {
    Exceptions::fake();
    Http::fake(['api.enablebanking.com/auth' => $outage()]);
    $this->app->instance(BankingProviderInterface::class, enableBankingProviderForTest());
    $user = User::factory()->onboarded()->create();

    $response = $this->actingAs($user)->postJson('/open-banking/authorize', [
        'aspsp_name' => 'Test Bank',
        'country' => 'ES',
    ]);

    $response->assertServiceUnavailable()
        ->assertExactJson(['message' => "The bank connection service isn't responding right now. Please try again in a moment."]);
    $this->assertDatabaseMissing('banking_connections', ['user_id' => $user->id]);
    Exceptions::assertNothingReported();
})->with('enable banking outages');

test('a provider outage answers reauthorize with a 503 and leaves the connection untouched', function (Closure $outage) {
    Exceptions::fake();
    Http::fake(['api.enablebanking.com/auth' => $outage()]);
    $this->app->instance(BankingProviderInterface::class, enableBankingProviderForTest());
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->expired()->create([
        'user_id' => $user->id,
        'authorization_id' => 'old-auth-id',
    ]);

    $response = $this->actingAs($user)->postJson("/open-banking/connections/{$connection->id}/reauthorize");

    // `error`, not `message`: the connections screen reads this endpoint's errors from there.
    $response->assertServiceUnavailable()
        ->assertExactJson(['error' => "The bank connection service isn't responding right now. Please try again in a moment."]);
    $connection->refresh();
    expect($connection->status)->toBe(BankingConnectionStatus::Expired)
        ->and($connection->authorization_id)->toBe('old-auth-id');
    Exceptions::assertNothingReported();
})->with('enable banking outages');

test('a provider outage sends the reconnect link back to the connections screen with a message', function () {
    Exceptions::fake();
    Http::fake(['api.enablebanking.com/auth' => Http::failedConnection()]);
    $this->app->instance(BankingProviderInterface::class, enableBankingProviderForTest());
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->expired()->create(['user_id' => $user->id]);

    $response = $this->actingAs($user)->get(route('open-banking.reconnect', $connection));

    $response->assertRedirect(route('settings.connections.index'))
        ->assertSessionHas('error', "The bank connection service isn't responding right now. Please try again in a moment.");
    expect($connection->refresh()->status)->toBe(BankingConnectionStatus::Expired);
    Exceptions::assertNothingReported();
});

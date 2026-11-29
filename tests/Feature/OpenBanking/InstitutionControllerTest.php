<?php

use App\Contracts\BankingProviderInterface;
use App\Models\User;
use Illuminate\Support\Facades\Exceptions;
use Illuminate\Support\Facades\Http;

test('authenticated users can list institutions', function () {
    $user = User::factory()->onboarded()->create();

    $mockProvider = Mockery::mock(BankingProviderInterface::class);
    $mockProvider->shouldReceive('getInstitutions')
        ->with('ES')
        ->once()
        ->andReturn([
            ['name' => 'Test Bank', 'country' => 'ES', 'logo' => 'https://example.com/logo.png', 'maximum_consent_validity' => 90, 'beta' => true],
            ['name' => 'Another Bank', 'country' => 'ES', 'logo' => null, 'maximum_consent_validity' => 180, 'beta' => false],
        ]);

    $this->app->instance(BankingProviderInterface::class, $mockProvider);

    $response = $this->actingAs($user)->getJson('/open-banking/institutions?country=ES');

    $response->assertOk();
    $response->assertJsonCount(2);
    $response->assertJsonFragment(['name' => 'Test Bank']);
    // The bank picker needs the beta flag to badge the row, so it has to survive
    // the trip through the controller.
    $response->assertJsonFragment(['name' => 'Test Bank', 'beta' => true]);
});

test('institutions endpoint requires country parameter', function () {
    $user = User::factory()->onboarded()->create();

    $response = $this->actingAs($user)->getJson('/open-banking/institutions');

    $response->assertUnprocessable();
});

test('institutions endpoint requires valid country code length', function () {
    $user = User::factory()->onboarded()->create();

    $response = $this->actingAs($user)->getJson('/open-banking/institutions?country=SPAIN');

    $response->assertUnprocessable();
});

test('guests cannot access institutions endpoint', function () {
    $response = $this->getJson('/open-banking/institutions?country=ES');

    $response->assertUnauthorized();
});

test('a provider outage answers the bank picker with a 503 and a message instead of a 500', function (Closure $outage) {
    config(['services.enablebanking.enabled' => true]);
    Exceptions::fake();
    Http::fake(['api.enablebanking.com/aspsps*' => $outage()]);
    $this->app->instance(BankingProviderInterface::class, enableBankingProviderForTest());

    $response = $this->actingAs(User::factory()->onboarded()->create())
        ->getJson('/open-banking/institutions?country=ES');

    $response->assertServiceUnavailable()
        ->assertExactJson(['message' => "The bank connection service isn't responding right now. Please try again in a moment."]);
    Exceptions::assertNothingReported();
})->with([
    'a timeout' => [fn () => fn () => Http::failedConnection()],
    'a 5xx' => [fn () => fn () => Http::response(['message' => 'Internal error'], 502)],
]);

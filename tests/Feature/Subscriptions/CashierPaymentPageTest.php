<?php

use App\Models\User;
use Stripe\Exception\InvalidRequestException;
use Stripe\PaymentIntent;
use Stripe\Service\PaymentIntentService;
use Stripe\StripeClient;

/*
 * Cashier's `GET /stripe/payment/{id}`: the page where a customer finishes a
 * payment Stripe holds for extra confirmation (3-D Secure, a new card). No
 * login: the payment intent id is the key, as in Cashier's own emails.
 */

/**
 * Bind a Stripe client whose payment intent lookup answers with the given
 * intent, or fails as Stripe does for an unknown id when given null.
 *
 * @param  array<string, mixed>|null  $intent
 */
function bindStripePaymentIntent(?array $intent): void
{
    $paymentIntents = Mockery::mock(PaymentIntentService::class);
    $expectation = $paymentIntents->shouldReceive('retrieve')
        ->with($intent['id'] ?? 'pi_missing', ['expand' => ['payment_method']]);

    $intent === null
        ? $expectation->andThrow(new InvalidRequestException('No such payment_intent'))
        : $expectation->andReturn(PaymentIntent::constructFrom($intent));

    $stripeClient = Mockery::mock(StripeClient::class);
    $stripeClient->paymentIntents = $paymentIntents;

    app()->bind(StripeClient::class, fn () => $stripeClient);
}

/**
 * @return array<string, mixed>
 */
function stripePaymentIntent(array $overrides = []): array
{
    return [
        'id' => 'pi_123',
        'object' => 'payment_intent',
        'amount' => 4999,
        'currency' => 'eur',
        'status' => 'requires_action',
        'client_secret' => 'pi_123_secret_abc',
        'payment_method_types' => ['card', 'sepa_debit'],
        'payment_method' => ['id' => 'pm_1', 'object' => 'payment_method', 'type' => 'card'],
        'customer' => null,
        ...$overrides,
    ];
}

test('it shows the payment with its amount and the intent the page needs', function () {
    config(['cashier.key' => 'pk_test_page']);
    bindStripePaymentIntent(stripePaymentIntent());

    $response = $this->get('/stripe/payment/pi_123')
        ->assertOk()
        ->assertSee("Your 49,99\u{00A0}€ payment", false)
        ->assertSee("Stripe('pk_test_page')", false)
        ->assertSee('paymentIntent: {"id":"pi_123","status":"requires_action","client_secret":"pi_123_secret_abc","payment_method_types":["card","sepa_debit"],"payment_method":{"id":"pm_1"}}', false)
        ->assertSee("? ('card' || paymentMethodTypes[0])", false)
        ->assertSee("errorMessage: ''", false)
        ->assertSee('data-redirect="'.url('/').'"', false);

    expect($response->getContent())->not->toContain('"amount"');
});

test('it is open to guests and signed-in users alike', function () {
    bindStripePaymentIntent(stripePaymentIntent());

    $this->actingAs(User::factory()->create())
        ->get('/stripe/payment/pi_123')
        ->assertOk();
});

test('it says the last attempt failed when Stripe redirects back with a failure', function () {
    bindStripePaymentIntent(stripePaymentIntent());

    $this->get('/stripe/payment/pi_123?redirect_status=failed')
        ->assertOk()
        ->assertSee("errorMessage: 'Something went wrong when trying to confirm the payment. Please try again.'", false);
});

test('it preselects the source type the redirect names when the intent allows it', function (string $sourceType, string $expected) {
    bindStripePaymentIntent(stripePaymentIntent());

    $this->get("/stripe/payment/pi_123?source_type={$sourceType}")
        ->assertOk()
        ->assertSee("? ({$expected} || paymentMethodTypes[0])", false);
})->with([
    'an allowed type' => ['sepa_debit', "'sepa_debit'"],
    'a type the intent does not allow' => ['ideal', 'null'],
]);

test('it sends the back button to a same-host redirect', function () {
    bindStripePaymentIntent(stripePaymentIntent());

    $this->get('/stripe/payment/pi_123?redirect=/settings/billing')
        ->assertOk()
        ->assertSee('data-redirect="'.url('/settings/billing').'"', false);
});

test('it refuses a redirect to another host or scheme', function (string $redirect) {
    bindStripePaymentIntent(stripePaymentIntent());

    $this->get('/stripe/payment/pi_123?redirect='.urlencode($redirect))->assertForbidden();
})->with([
    'another host' => ['https://evil.example/steal'],
    'a protocol-relative url' => ['//evil.example/steal'],
    'a host that only starts like ours' => ['http://localhost.evil.example/'],
    'a javascript url' => ['javascript:alert(1)'],
]);

test('it is a 404 for a payment Stripe does not know', function () {
    bindStripePaymentIntent(null);

    $this->get('/stripe/payment/pi_missing')->assertNotFound();
});

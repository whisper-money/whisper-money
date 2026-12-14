<?php

use App\Services\Subscriptions\UpcomingCharge;
use Illuminate\Support\Facades\Cache;
use Laravel\Cashier\Invoice;
use Laravel\Cashier\Subscription;
use Stripe\Invoice as StripeInvoice;

/**
 * A subscription whose upcoming-invoice preview is answered by `$preview`,
 * expected to be asked exactly `$times` times.
 */
function subscriptionPreviewing(Closure $preview, int $times = 1): Subscription
{
    $subscription = Mockery::mock(Subscription::class)->makePartial();
    $subscription->id = 4242;
    $subscription->shouldReceive('upcomingInvoice')->times($times)->andReturnUsing($preview);

    return $subscription;
}

function previewDue(int $amount, string $currency = 'eur'): Invoice
{
    $invoice = Mockery::mock(Invoice::class);
    $invoice->shouldReceive('rawAmountDue')->andReturn($amount);
    $invoice->shouldReceive('asStripeInvoice')->andReturn(StripeInvoice::constructFrom(['currency' => $currency]));

    return $invoice;
}

beforeEach(function () {
    Cache::forget('trial-first-charge:4242');
});

test('it quotes the amount due on the upcoming invoice, and asks Stripe once', function () {
    $subscription = subscriptionPreviewing(fn () => previewDue(3236));
    $charge = app(UpcomingCharge::class);

    expect($charge->for($subscription))->toBe(['amount' => 3236, 'currency' => 'eur'])
        ->and($charge->for($subscription))->toBe(['amount' => 3236, 'currency' => 'eur']);
});

test('nothing due is no charge to quote', function () {
    expect(app(UpcomingCharge::class)->for(subscriptionPreviewing(fn () => previewDue(0))))->toBeNull();
});

test('a failed preview is no charge, and is not asked again right away', function () {
    $subscription = subscriptionPreviewing(fn () => throw new RuntimeException('Stripe is down'));
    $charge = app(UpcomingCharge::class);

    expect($charge->for($subscription))->toBeNull()
        ->and($charge->for($subscription))->toBeNull();
});

test('a fresh figure skips the cached preview and refreshes it', function () {
    Cache::put('upcoming-charge:4242', ['invoice' => ['amount' => 5394, 'currency' => 'eur']]);
    $charge = app(UpcomingCharge::class);

    expect($charge->for(subscriptionPreviewing(fn () => previewDue(3236)), fresh: true))
        ->toBe(['amount' => 3236, 'currency' => 'eur'])
        ->and($charge->for(subscriptionPreviewing(fn () => previewDue(1), times: 0)))
        ->toBe(['amount' => 3236, 'currency' => 'eur']);
});

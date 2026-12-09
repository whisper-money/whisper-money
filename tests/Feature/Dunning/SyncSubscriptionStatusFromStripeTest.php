<?php

use App\Listeners\SyncSubscriptionStatusFromStripe;
use App\Mail\Drip\PaymentFailedEmail;
use App\Models\FailedInvoice;
use App\Models\User;
use Illuminate\Support\Facades\Mail;
use Laravel\Cashier\Events\WebhookHandled;
use Stripe\Exception\ApiConnectionException;
use Stripe\Service\SubscriptionService;
use Stripe\StripeClient;

beforeEach(function () {
    Mail::fake();

    config(['mail.drip_emails_enabled' => true, 'cashier.webhook.secret' => null]);
});

function trialSubscriber(string $status = 'active'): User
{
    $user = User::factory()->create(['stripe_id' => 'cus_trial', 'locale' => 'en']);

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_trial',
        'stripe_status' => $status,
        'stripe_price' => 'price_yearly',
        'trial_ends_at' => now()->subHour(),
    ]);

    return $user;
}

/**
 * A `customer.subscription.updated` event carrying the subscription as it was
 * when Stripe created the event.
 *
 * @return array<string, mixed>
 */
function subscriptionUpdatedEvent(string $status, string $previousStatus): array
{
    return [
        'id' => 'evt_'.fake()->unique()->bothify('########'),
        'type' => 'customer.subscription.updated',
        'data' => [
            'object' => [
                'object' => 'subscription',
                'id' => 'sub_trial',
                'customer' => 'cus_trial',
                'status' => $status,
                'trial_end' => now()->subHour()->getTimestamp(),
                'cancel_at_period_end' => false,
                'cancel_at' => null,
                'canceled_at' => null,
                'metadata' => [],
                'items' => ['object' => 'list', 'data' => [[
                    'id' => 'si_trial',
                    'quantity' => 1,
                    'price' => ['id' => 'price_yearly', 'product' => 'prod_whisper'],
                ]]],
            ],
            'previous_attributes' => ['status' => $previousStatus],
        ],
    ];
}

/**
 * @return array<string, mixed>
 */
function firstChargeFailedEvent(): array
{
    $periodStart = now()->getTimestamp();

    return [
        'id' => 'evt_'.fake()->unique()->bothify('########'),
        'type' => 'invoice.payment_failed',
        'data' => ['object' => [
            'object' => 'invoice',
            'id' => 'in_trial',
            'customer' => 'cus_trial',
            'status' => 'open',
            'amount_due' => 4999,
            'currency' => 'eur',
            'billing_reason' => 'subscription_cycle',
            'attempt_count' => 1,
            'next_payment_attempt' => now()->addDays(2)->getTimestamp(),
            'parent' => ['subscription_details' => ['subscription' => 'sub_trial']],
            'lines' => ['data' => [[
                'amount' => 4999,
                'period' => ['start' => $periodStart, 'end' => $periodStart + 365 * 86400],
            ]]],
        ]],
    ];
}

test('a stale update landing after the move to past_due no longer leaves the subscription active', function () {
    $user = trialSubscriber('trialing');
    fakeStripeForDunning(invoiceStatus: 'open', subscriptionStatus: 'past_due');

    // The trial ends (trialing → active), the first charge fails an hour later
    // (active → past_due), and the trial's update is delivered last.
    $this->postJson(route('cashier.webhook'), subscriptionUpdatedEvent('past_due', 'active'))->assertOk();
    $this->postJson(route('cashier.webhook'), firstChargeFailedEvent())->assertOk();
    $this->postJson(route('cashier.webhook'), subscriptionUpdatedEvent('active', 'trialing'))->assertOk();

    expect($user->subscription('default')->fresh()->stripe_status)->toBe('past_due');
    Mail::assertQueued(PaymentFailedEmail::class, fn (PaymentFailedEmail $mail) => $mail->hasTo($user->email)
        && $mail->invoice->is_first_charge_after_trial);
});

test('the first email goes out and the status is put right when the stale update lands before the failure', function () {
    $user = trialSubscriber('trialing');
    $reads = fakeStripeForDunning(invoiceStatus: 'open', subscriptionStatus: 'past_due');

    // No failed invoice is open yet when the stale update lands, so the
    // listener leaves it; the email's own check asks Stripe and puts it right.
    $this->postJson(route('cashier.webhook'), subscriptionUpdatedEvent('past_due', 'active'))->assertOk();
    $this->postJson(route('cashier.webhook'), subscriptionUpdatedEvent('active', 'trialing'))->assertOk();
    $this->postJson(route('cashier.webhook'), firstChargeFailedEvent())->assertOk();

    expect($user->subscription('default')->fresh()->stripe_status)->toBe('past_due')
        ->and($reads['invoices'])->toBe(1);
    Mail::assertQueued(PaymentFailedEmail::class, fn (PaymentFailedEmail $mail) => $mail->hasTo($user->email));
});

test('a subscription with no failed invoice open is left as Cashier wrote it', function () {
    trialSubscriber();
    $reads = fakeStripeForDunning(subscriptionStatus: 'past_due');

    app(SyncSubscriptionStatusFromStripe::class)->handle(new WebhookHandled(subscriptionUpdatedEvent('active', 'trialing')));

    expect($reads['subscriptions'])->toBe(0);
    expect(User::query()->sole()->subscription('default')->stripe_status)->toBe('active');
});

test('a subscription with a failed invoice open takes the status Stripe has now', function () {
    $user = trialSubscriber();
    FailedInvoice::factory()->create(['user_id' => $user->id, 'stripe_subscription_id' => 'sub_trial']);
    fakeStripeForDunning(subscriptionStatus: 'past_due');

    app(SyncSubscriptionStatusFromStripe::class)->handle(new WebhookHandled(subscriptionUpdatedEvent('active', 'trialing')));

    expect($user->subscription('default')->fresh()->stripe_status)->toBe('past_due');
});

test('other events are not re-read', function () {
    $user = trialSubscriber();
    FailedInvoice::factory()->create(['user_id' => $user->id, 'stripe_subscription_id' => 'sub_trial']);
    $reads = fakeStripeForDunning();

    app(SyncSubscriptionStatusFromStripe::class)->handle(new WebhookHandled([
        ...subscriptionUpdatedEvent('active', 'trialing'),
        'type' => 'customer.subscription.created',
    ]));

    expect($reads['subscriptions'])->toBe(0);
});

test('a subscription Stripe cannot be read for is left as Cashier wrote it', function () {
    $user = trialSubscriber();
    FailedInvoice::factory()->create(['user_id' => $user->id, 'stripe_subscription_id' => 'sub_trial']);
    fakeStripeForDunning();
    $subscriptions = Mockery::mock(SubscriptionService::class);
    $subscriptions->shouldReceive('retrieve')->andThrow(new ApiConnectionException('down'));
    app(StripeClient::class)->subscriptions = $subscriptions;

    app(SyncSubscriptionStatusFromStripe::class)->handle(new WebhookHandled(subscriptionUpdatedEvent('active', 'trialing')));

    expect($user->subscription('default')->fresh()->stripe_status)->toBe('active');
});

test('a status other than active or past due is left to the events that bring it', function () {
    $user = trialSubscriber();
    FailedInvoice::factory()->create(['user_id' => $user->id, 'stripe_subscription_id' => 'sub_trial']);
    fakeStripeForDunning(subscriptionStatus: 'canceled');

    app(SyncSubscriptionStatusFromStripe::class)->handle(new WebhookHandled(subscriptionUpdatedEvent('active', 'trialing')));

    expect($user->subscription('default')->fresh())
        ->stripe_status->toBe('active')
        ->ends_at->toBeNull();
});

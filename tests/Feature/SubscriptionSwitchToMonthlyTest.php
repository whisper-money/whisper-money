<?php

use App\Actions\Subscription\SwapLatamToStandard;
use App\Enums\CancellationOffer;
use App\Enums\CancellationOutcome;
use App\Enums\CancellationReason;
use App\Listeners\SyncMonthlySwitchFromStripe;
use App\Models\CancellationSurveyResponse;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\Cache;
use Inertia\Testing\AssertableInertia as Assert;
use Laravel\Cashier\Events\WebhookHandled;
use Stripe\Exception\ApiConnectionException;
use Stripe\Service\SubscriptionItemService;
use Stripe\Service\SubscriptionScheduleService;
use Stripe\Service\SubscriptionService;
use Stripe\StripeClient;
use Stripe\Subscription as StripeSubscription;
use Stripe\SubscriptionItem as StripeSubscriptionItem;
use Stripe\SubscriptionSchedule;

beforeEach(function () {
    config(['subscriptions.enabled' => true]);
    $this->freezeSecond();

    // The price-to-lookup-key map Stripe would answer with, so nothing reaches it.
    Cache::put('stripe_lookup_keys_by_price_id', [
        'price_high_monthly' => 'whisper_pro_monthly_high',
        'price_high_yearly' => 'whisper_pro_yearly_high',
        'price_latam_monthly' => 'whisper_pro_latam_monthly',
        'price_latam_yearly' => 'whisper_pro_latam_yearly',
    ], now()->addDay());
    Cache::put('stripe_price_id:whisper_pro_monthly_high', 'price_high_monthly', now()->addHour());
    Cache::put('stripe_price_id:whisper_pro_latam_monthly', 'price_latam_monthly', now()->addHour());
});

/**
 * A subscriber paying the standard yearly price, past their trial.
 *
 * @param  array<string, mixed>  $attributes
 */
function yearlySubscriber(array $attributes = []): User
{
    $user = User::factory()->onboarded()->create(['stripe_id' => 'cus_monthly_'.fake()->uuid()]);

    $subscription = $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_monthly_'.fake()->bothify('########'),
        'stripe_status' => 'active',
        'stripe_price' => 'price_high_yearly',
        'quantity' => 1,
        'trial_ends_at' => now()->subYear(),
        'ends_at' => null,
        ...$attributes,
    ]);

    $subscription->items()->create([
        'stripe_id' => 'si_monthly_'.$subscription->id,
        'stripe_product' => 'prod_pro',
        'stripe_price' => $subscription->stripe_price,
        'quantity' => 1,
    ]);

    return $user;
}

/**
 * A Stripe client that answers the reads the flow makes and records every
 * subscription update, schedule call and release it is sent.
 *
 * @param  array<string, mixed>  $subscription  What the Stripe subscription carries on top of an active one.
 */
function fakeStripeForMonthlySwitch(array $subscription = [], int $periodEnd = 0, ?Throwable $scheduleUpdateFailure = null): ArrayObject
{
    $sent = new ArrayObject(['updates' => [], 'created' => [], 'scheduled' => [], 'released' => []]);
    $periodEnd = $periodEnd ?: now()->addMonths(2)->getTimestamp();

    $subscriptions = Mockery::mock(SubscriptionService::class);
    $subscriptions->shouldReceive('retrieve')->andReturnUsing(fn (string $id) => StripeSubscription::constructFrom([
        'id' => $id,
        'status' => 'active',
        'discounts' => [],
        'pause_collection' => null,
        'schedule' => null,
        'items' => ['object' => 'list', 'data' => [['id' => 'si_x', 'current_period_end' => $periodEnd]]],
        ...$subscription,
    ]));
    $subscriptions->shouldReceive('update')->andReturnUsing(function (string $id, array $options) use ($sent): StripeSubscription {
        $sent['updates'] = [...$sent['updates'], $options];

        return StripeSubscription::constructFrom(['id' => $id, 'status' => 'active', 'cancel_at_period_end' => true]);
    });

    $schedules = Mockery::mock(SubscriptionScheduleService::class);
    $schedules->shouldReceive('create')->andReturnUsing(function (array $options) use ($sent, $periodEnd): SubscriptionSchedule {
        $sent['created'] = [...$sent['created'], $options];

        // What `from_subscription` copies over: the item and the VAT rate
        // Cashier puts on every subscription.
        return SubscriptionSchedule::constructFrom([
            'id' => 'sub_sched_1',
            'phases' => [[
                'start_date' => now()->subMonths(10)->getTimestamp(),
                'end_date' => $periodEnd,
                'items' => [['price' => ['id' => 'price_high_yearly'], 'quantity' => 1, 'tax_rates' => []]],
                'default_tax_rates' => [['id' => 'txr_vat']],
                'automatic_tax' => ['enabled' => false],
            ]],
        ]);
    });
    $update = $schedules->shouldReceive('update');

    if ($scheduleUpdateFailure !== null) {
        $update->andThrow($scheduleUpdateFailure);
    } else {
        $update->andReturnUsing(function (string $id, array $options) use ($sent): SubscriptionSchedule {
            $sent['scheduled'] = [...$sent['scheduled'], $options];

            return SubscriptionSchedule::constructFrom(['id' => $id]);
        });
    }

    $schedules->shouldReceive('release')->andReturnUsing(function (string $id) use ($sent): SubscriptionSchedule {
        $sent['released'] = [...$sent['released'], $id];

        return SubscriptionSchedule::constructFrom(['id' => $id, 'status' => 'released']);
    });

    $items = Mockery::mock(SubscriptionItemService::class);
    $items->shouldReceive('retrieve')->andReturnUsing(fn (string $id) => StripeSubscriptionItem::constructFrom([
        'id' => $id,
        'current_period_end' => $periodEnd,
    ]));

    $stripeClient = Mockery::mock(StripeClient::class);
    $stripeClient->subscriptions = $subscriptions;
    $stripeClient->subscriptionSchedules = $schedules;
    $stripeClient->subscriptionItems = $items;
    app()->bind(StripeClient::class, fn () => $stripeClient);

    return $sent;
}

function monthlySwitchAnswer(User $user, CancellationReason $reason = CancellationReason::NotUsingEnough): CancellationSurveyResponse
{
    return CancellationSurveyResponse::factory()->for($user)->create([
        'stripe_subscription_id' => $user->subscription('default')->stripe_id,
        'reason' => $reason,
        'on_trial' => false,
    ]);
}

describe('the switch to monthly offer', function () {
    test('is what "not using it enough" gets on a paid yearly plan, from the next renewal', function () {
        $user = yearlySubscriber();
        $renewal = now()->addMonths(2)->toImmutable();
        fakeStripeForMonthlySwitch(periodEnd: $renewal->getTimestamp());

        $this->actingAs($user)
            ->postJson(route('settings.billing.cancellation.store'), ['reason' => 'not_using_enough'])
            ->assertCreated()
            ->assertJsonCount(1, 'offers')
            ->assertJsonPath('offers.0.offer', 'switch_to_monthly')
            ->assertJsonPath('offers.0.switchesAt', $renewal->toIso8601String())
            ->assertJsonPath('offers.0.price', 8.99)
            ->assertJsonPath('offers.0.yearlyPrice', 53.94);

        expect($user->cancellationSurveyResponses()->sole()->offer_shown)->toBe(CancellationOffer::SwitchToMonthly);
    });

    test('quotes the monthly price of the tier they pay', function () {
        $user = yearlySubscriber(['stripe_price' => 'price_latam_yearly']);
        fakeStripeForMonthlySwitch();

        $this->actingAs($user)
            ->postJson(route('settings.billing.cancellation.store'), ['reason' => 'not_using_enough'])
            ->assertJsonPath('offers.0.offer', 'switch_to_monthly')
            ->assertJsonPath('offers.0.price', 3.99)
            ->assertJsonPath('offers.0.yearlyPrice', 23.88);
    });

    test('is not offered for another reason', function () {
        $user = yearlySubscriber();
        fakeStripeForMonthlySwitch();

        $this->actingAs($user)
            ->postJson(route('settings.billing.cancellation.store'), ['reason' => 'just_trying'])
            ->assertJsonPath('offers', []);
    });

    test('is not offered when there is no honest switch to make', function (Closure $makeUser, array $stripeSubscription) {
        $user = $makeUser();
        fakeStripeForMonthlySwitch($stripeSubscription);

        $this->actingAs($user)
            ->postJson(route('settings.billing.cancellation.store'), ['reason' => 'not_using_enough'])
            ->assertCreated()
            ->assertJsonPath('offers', fn (array $offers) => ! in_array('switch_to_monthly', array_column($offers, 'offer'), true));
    })->with([
        'a monthly plan' => [fn () => yearlySubscriber(['stripe_price' => 'price_high_monthly']), []],
        'a yearly trial' => [fn () => yearlySubscriber(['stripe_status' => 'trialing', 'trial_ends_at' => now()->addDays(5)]), []],
        'a discount, which the next phase would not carry' => [fn () => yearlySubscriber(), ['discounts' => [['id' => 'di_founder']]]],
        'a schedule we did not build' => [fn () => yearlySubscriber(), ['schedule' => 'sub_sched_other']],
        'a pause set in Stripe' => [fn () => yearlySubscriber(), ['pause_collection' => ['behavior' => 'void']]],
        'an unknown price' => [fn () => yearlySubscriber(['stripe_price' => 'price_unknown']), []],
    ]);

    test('nothing is offered while the schedule is attached, for any reason', function (string $reason, string $switchesAt, string $price) {
        $user = yearlySubscriber(['switches_to_monthly_at' => CarbonImmutable::parse($switchesAt), 'stripe_price' => $price]);
        fakeStripeForMonthlySwitch(['schedule' => 'sub_sched_1']);

        $this->actingAs($user)
            ->postJson(route('settings.billing.cancellation.store'), ['reason' => $reason])
            ->assertCreated()
            ->assertJsonPath('offers', []);
    })->with(['not_using_enough', 'too_expensive'])->with([
        'still to come' => ['+2 months', 'price_high_yearly'],
        // Monthly now, but no pause or yearly swap while Stripe still schedules it.
        'in its first monthly month' => ['-1 week', 'price_high_monthly'],
    ]);
});

describe('taking the switch to monthly', function () {
    test('schedules the monthly price from the renewal, and records the save', function () {
        $user = yearlySubscriber();
        $renewal = now()->addMonths(2)->toImmutable();
        $sent = fakeStripeForMonthlySwitch(periodEnd: $renewal->getTimestamp());
        $answer = monthlySwitchAnswer($user);
        $subscription = $user->subscription('default');

        $this->actingAs($user)
            ->post(route('settings.billing.cancellation.switch-to-monthly', $answer))
            ->assertRedirect(route('settings.billing'))
            ->assertSessionHas('success');

        expect($sent['created'])->toBe([['from_subscription' => $subscription->stripe_id]])
            ->and($sent['scheduled'])->toBe([[
                'end_behavior' => 'release',
                'phases' => [
                    [
                        'items' => [['price' => 'price_high_yearly', 'quantity' => 1, 'tax_rates' => []]],
                        'default_tax_rates' => ['txr_vat'],
                        'start_date' => now()->subMonths(10)->getTimestamp(),
                        'end_date' => $renewal->getTimestamp(),
                    ],
                    [
                        // The VAT rate carries over to the monthly renewal.
                        'items' => [['price' => 'price_high_monthly', 'quantity' => 1, 'tax_rates' => []]],
                        'default_tax_rates' => ['txr_vat'],
                        'duration' => ['interval' => 'month', 'interval_count' => 1],
                        'proration_behavior' => 'none',
                    ],
                ],
            ]])
            // Nothing is charged or changed on the subscription itself now.
            ->and($sent['updates'])->toBe([])
            ->and($sent['released'])->toBe([])
            ->and($subscription->refresh()->switches_to_monthly_at->equalTo($renewal))->toBeTrue();

        $answer->refresh();

        expect($answer->outcome)->toBe(CancellationOutcome::Saved)
            ->and($answer->offer_accepted)->toBe(CancellationOffer::SwitchToMonthly);
    });

    test('refuses a plan that can no longer switch', function () {
        $user = yearlySubscriber(['stripe_price' => 'price_high_monthly']);
        $sent = fakeStripeForMonthlySwitch();
        $answer = monthlySwitchAnswer($user);

        $this->actingAs($user)
            ->post(route('settings.billing.cancellation.switch-to-monthly', $answer))
            ->assertSessionHasErrors('cancellation');

        expect($sent['created'])->toBe([])
            ->and($answer->refresh()->outcome)->toBeNull();
    });

    test('a Stripe failure takes the half-built schedule off and leaves the answer open', function () {
        $user = yearlySubscriber();
        $sent = fakeStripeForMonthlySwitch(scheduleUpdateFailure: new ApiConnectionException('down'));
        $answer = monthlySwitchAnswer($user);

        $this->actingAs($user)
            ->post(route('settings.billing.cancellation.switch-to-monthly', $answer))
            ->assertSessionHasErrors('cancellation');

        expect($sent['released'])->toBe(['sub_sched_1'])
            ->and($user->subscription('default')->refresh()->switches_to_monthly_at)->toBeNull()
            ->and($answer->refresh()->outcome)->toBeNull();
    });
});

describe('with a switch on record', function () {
    test('cancelling releases the schedule first, so Stripe accepts the cancellation', function (string $switchesAt) {
        $user = yearlySubscriber(['switches_to_monthly_at' => CarbonImmutable::parse($switchesAt)]);
        $sent = fakeStripeForMonthlySwitch(['schedule' => 'sub_sched_1']);
        $answer = monthlySwitchAnswer($user, CancellationReason::Other);

        $this->actingAs($user)
            ->post(route('settings.billing.cancellation.cancel', $answer))
            ->assertRedirect(route('settings.billing'))
            ->assertSessionHasNoErrors();

        expect($sent['released'])->toBe(['sub_sched_1'])
            ->and($sent['updates'][0])->toBe(['cancel_at_period_end' => true])
            ->and($user->subscription('default')->refresh()->switches_to_monthly_at)->toBeNull()
            ->and($answer->refresh()->outcome)->toBe(CancellationOutcome::Canceled);
    })->with([
        'still to come' => ['+2 months'],
        // The schedule stays on through the first monthly month.
        'in its first monthly month' => ['-1 week'],
    ]);

    test('the billing page says when the plan moves to monthly and at what price', function () {
        $switchesAt = now()->addMonths(2)->toImmutable();
        $user = yearlySubscriber(['switches_to_monthly_at' => $switchesAt]);
        fakeStripeForMonthlySwitch();

        $this->actingAs($user)
            ->get(route('settings.billing'))
            ->assertInertia(fn (Assert $page) => $page
                ->component('settings/billing')
                ->where('subscription.monthlySwitch.switchesAt', $switchesAt->toIso8601String())
                ->where('subscription.monthlySwitch.price', 8.99));
    });

    test('the billing page shows no switch once the renewal has passed', function () {
        $user = yearlySubscriber(['switches_to_monthly_at' => now()->subDay()]);
        fakeStripeForMonthlySwitch();

        $this->actingAs($user)
            ->get(route('settings.billing'))
            ->assertInertia(fn (Assert $page) => $page->where('subscription.monthlySwitch', null));
    });

    test('a latam subscriber is not offered the standard swap, which the schedule would undo', function () {
        $user = yearlySubscriber(['stripe_price' => 'price_latam_yearly', 'switches_to_monthly_at' => now()->addMonths(2)]);

        expect(app(SwapLatamToStandard::class)->standardPlanFor($user, $user->subscription('default')))->toBeNull();
    });
});

describe('keeping yearly', function () {
    test('releases the schedule before the renewal, and the plan renews yearly as before', function () {
        $user = yearlySubscriber(['switches_to_monthly_at' => now()->addMonths(2)]);
        $sent = fakeStripeForMonthlySwitch(['schedule' => 'sub_sched_1']);

        $this->actingAs($user)
            ->from(route('settings.billing'))
            ->delete(route('settings.billing.monthly-switch.destroy'))
            ->assertRedirect(route('settings.billing'))
            ->assertSessionHas('success');

        expect($sent['released'])->toBe(['sub_sched_1'])
            ->and($user->subscription('default')->refresh()->switches_to_monthly_at)->toBeNull();
    });

    test('there is nothing to undo once the renewal has passed, or without a switch', function (array $attributes) {
        $user = yearlySubscriber($attributes);
        $sent = fakeStripeForMonthlySwitch(['schedule' => 'sub_sched_1']);

        $this->actingAs($user)
            ->from(route('settings.billing'))
            ->delete(route('settings.billing.monthly-switch.destroy'))
            ->assertSessionHasErrors('monthlySwitch');

        expect($sent['released'])->toBe([]);
    })->with([
        'renewal passed' => [['switches_to_monthly_at' => now()->subWeek(), 'stripe_price' => 'price_high_monthly']],
        'no switch' => [[]],
    ]);
});

describe('syncing from Stripe', function () {
    test('a schedule gone from Stripe clears the switch', function () {
        $user = yearlySubscriber(['switches_to_monthly_at' => now()->subWeeks(5)]);
        fakeStripeForMonthlySwitch();
        $subscription = $user->subscription('default');

        app(SyncMonthlySwitchFromStripe::class)->handle(new WebhookHandled([
            'type' => 'customer.subscription.updated',
            'data' => ['object' => ['id' => $subscription->stripe_id, 'schedule' => null]],
        ]));

        expect($subscription->refresh()->switches_to_monthly_at)->toBeNull();
    });

    test('an old event cannot clear a switch Stripe still has', function () {
        $user = yearlySubscriber(['switches_to_monthly_at' => now()->addMonths(2)]);
        fakeStripeForMonthlySwitch(['schedule' => 'sub_sched_1']);
        $subscription = $user->subscription('default');

        app(SyncMonthlySwitchFromStripe::class)->handle(new WebhookHandled([
            'type' => 'customer.subscription.updated',
            'data' => ['object' => ['id' => $subscription->stripe_id, 'schedule' => null]],
        ]));

        expect($subscription->refresh()->switches_to_monthly_at)->not->toBeNull();
    });

    test('an ended subscription clears the switch without asking Stripe', function () {
        $user = yearlySubscriber(['switches_to_monthly_at' => now()->addMonths(2)]);
        $subscription = $user->subscription('default');

        app(SyncMonthlySwitchFromStripe::class)->handle(new WebhookHandled([
            'type' => 'customer.subscription.deleted',
            'data' => ['object' => ['id' => $subscription->stripe_id, 'schedule' => null]],
        ]));

        expect($subscription->refresh()->switches_to_monthly_at)->toBeNull();
    });
});

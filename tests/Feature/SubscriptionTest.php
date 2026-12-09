<?php

use App\Contracts\BankingProviderInterface;
use App\Enums\BankingConnectionStatus;
use App\Http\Middleware\HandleInertiaRequests;
use App\Models\Account;
use App\Models\BankingConnection;
use App\Models\Category;
use App\Models\Transaction;
use App\Models\User;
use App\Models\UserLead;
use Illuminate\Http\RedirectResponse;
use Illuminate\Support\Facades\Cache;
use Laravel\Cashier\Checkout;
use Laravel\Cashier\SubscriptionBuilder;
use Stripe\Service\PromotionCodeService;
use Stripe\StripeClient;

beforeEach(function () {
    config([
        'subscriptions.enabled' => true,
    ]);
});

test('guests cannot access subscription pages', function () {
    $this->get(route('subscribe'))->assertRedirect(route('register'));
    $this->get(route('subscribe.checkout'))->assertRedirect(route('register'));
    $this->get(route('subscribe.success'))->assertRedirect(route('register'));
});

test('users without subscription are redirected to paywall when accessing protected routes', function () {
    $user = User::factory()->onboarded()->create();

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertRedirect(route('subscribe'));
    $this->get(route('accounts.list'))->assertRedirect(route('subscribe'));
    $this->get(route('transactions.index'))->assertRedirect(route('subscribe'));
});

test('users can view the paywall page', function () {
    $user = User::factory()->onboarded()->create();

    $this->actingAs($user);

    $this->get(route('subscribe'))->assertOk();
});

test('paywall page includes user stats', function () {
    $user = User::factory()->onboarded()->create();

    $account = Account::factory()->for($user)->create(['currency_code' => 'USD']);
    Transaction::factory()->count(3)->for($user)->for($account)->create();
    Category::factory()->count(2)->for($user)->create();

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('subscription/paywall')
            ->has('stats')
            ->has('stats.accountsCount')
            ->has('stats.transactionsCount')
            ->has('stats.categoriesCount')
            ->where('stats.accountsCount', 1)
            ->where('stats.transactionsCount', 3)
        );
});

test('the paywall credits its checkout to the prompt that sent the user there', function (array $query, string $source) {
    $user = User::factory()->onboarded()->create();

    $this->actingAs($user);

    $this->get(route('subscribe', $query))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('subscription/paywall')
            ->where('source', $source)
        );
})->with([
    'a plain visit' => [[], 'paywall'],
    'the custom dashboards prompt' => [['source' => 'custom_dashboard'], 'custom_dashboard'],
    'an unknown point' => [['source' => 'bogus'], 'paywall'],
    'a point that never sends to the paywall' => [['source' => 'second_offer'], 'paywall'],
    'a non-string value' => [['source' => ['custom_dashboard']], 'paywall'],
]);

test('paywall stats leave onboarding estimates out of the transactions count', function () {
    $user = User::factory()->onboarded()->create();
    Transaction::factory()->count(2)->for($user)->create();
    giveOnboardingEstimates($user, 4);

    $this->actingAs($user)
        ->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('subscription/paywall')
            ->where('stats.transactionsCount', 2)
        );
});

test('paywall stats count the uncategorized movements and the accounts kept by hand', function () {
    $user = User::factory()->onboarded()->create();

    $manual = Account::factory()->for($user)->create(['currency_code' => 'EUR']);
    Account::factory()->for($user)->create(['currency_code' => 'EUR', 'archived_at' => now()]);
    Account::factory()->for($user)->connected()->create(['currency_code' => 'EUR']);
    $category = Category::factory()->for($user)->create();
    Transaction::factory()->count(2)->for($user)->for($manual)->create(['category_id' => null]);
    Transaction::factory()->for($user)->for($manual)->create(['category_id' => $category->id]);

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->where('stats.uncategorizedCount', 2)
            ->where('stats.manualAccountsCount', 1)
        );

    // The soft gate is still marked as seen on view, as before.
    expect($user->fresh()->paywall_seen_at)->not->toBeNull();
});

test('paywall stats are zero for a user with nothing to sort and nothing kept by hand', function () {
    $user = User::factory()->onboarded()->create();

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->where('stats.uncategorizedCount', 0)
            ->where('stats.manualAccountsCount', 0)
        );
});

test('subscribed users are redirected from paywall to dashboard', function () {
    $user = User::factory()->onboarded()->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_test123',
        'stripe_status' => 'active',
        'stripe_price' => 'price_test123',
    ]);

    $this->actingAs($user);

    $this->get(route('subscribe'))->assertRedirect(route('dashboard'));
});

test('subscribed users can access protected routes', function () {
    $user = User::factory()->onboarded()->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_test123',
        'stripe_status' => 'active',
        'stripe_price' => 'price_test123',
    ]);

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertOk();
});

test('past due subscribed users can access protected routes during stripe retries', function () {
    $user = User::factory()->onboarded()->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_past_due_test123',
        'stripe_status' => 'past_due',
        'stripe_price' => 'price_test123',
    ]);

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertOk();
});

test('canceled subscribed users can use free plan without bank connections', function () {
    $user = User::factory()->onboarded()->create(['paywall_seen_at' => now()]);

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_canceled_test123',
        'stripe_status' => 'canceled',
        'stripe_price' => 'price_test123',
        'ends_at' => now()->subMinute(),
    ]);

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertOk();
});

test('canceled subscribed users cannot use paid bank connection features', function () {
    $user = User::factory()->onboarded()->create(['paywall_seen_at' => now()]);
    BankingConnection::factory()->for($user)->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_canceled_with_bank_test123',
        'stripe_status' => 'canceled',
        'stripe_price' => 'price_test123',
        'ends_at' => now()->subMinute(),
    ]);

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertRedirect(route('subscribe'));
});

test('canceled subscribed users with bank connections can access connections settings', function () {
    $user = User::factory()->onboarded()->create(['paywall_seen_at' => now()]);
    BankingConnection::factory()->for($user)->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_canceled_settings_test123',
        'stripe_status' => 'canceled',
        'stripe_price' => 'price_test123',
        'ends_at' => now()->subMinute(),
    ]);

    $this->actingAs($user);

    $this->get(route('settings.connections.index'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('settings/connections')
            ->has('connections', 1)
        );
});

test('paywall lets canceled subscribed users with bank connections manage connections for free plan', function () {
    $user = User::factory()->onboarded()->create(['paywall_seen_at' => now()]);
    BankingConnection::factory()->for($user)->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_canceled_manage_connections_test123',
        'stripe_status' => 'canceled',
        'stripe_price' => 'price_test123',
        'ends_at' => now()->subMinute(),
    ]);

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('subscription/paywall')
            ->where('canUseFreePlan', false)
            ->where('canManageConnectionsForFreePlan', true)
        );
});

test('paywall does not show manage connections option during onboarding', function () {
    $user = User::factory()->notOnboarded()->create(['paywall_seen_at' => now()]);
    BankingConnection::factory()->for($user)->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_canceled_onboarding_test123',
        'stripe_status' => 'canceled',
        'stripe_price' => 'price_test123',
        'ends_at' => now()->subMinute(),
    ]);

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('subscription/paywall')
            ->where('canManageConnectionsForFreePlan', false)
        );
});

test('users can view the success page after subscribing', function () {
    $user = User::factory()->onboarded()->create();

    $this->actingAs($user);

    $this->get(route('subscribe.success'))->assertOk();
});

test('cancel route redirects to paywall', function () {
    $user = User::factory()->onboarded()->create();

    $this->actingAs($user);

    $this->get(route('subscribe.cancel'))->assertRedirect(route('subscribe'));
});

test('subscription middleware allows access when subscriptions are disabled', function () {
    config(['subscriptions.enabled' => false]);

    $user = User::factory()->onboarded()->create();

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertOk();
});

test('hasProPlan returns true when subscriptions are disabled', function () {
    config(['subscriptions.enabled' => false]);

    $user = User::factory()->create();

    expect($user->hasProPlan())->toBeTrue();
});

test('hasProPlan returns false for unsubscribed users when subscriptions are enabled', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->create();

    expect($user->hasProPlan())->toBeFalse();
});

test('hasProPlan returns true for subscribed users', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_test123',
        'stripe_status' => 'active',
        'stripe_price' => 'price_test123',
    ]);

    expect($user->hasProPlan())->toBeTrue();
});

test('hasProPlan returns true for past due users during stripe retries', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_past_due_test123',
        'stripe_status' => 'past_due',
        'stripe_price' => 'price_test123',
    ]);

    expect($user->hasProPlan())->toBeTrue();
    expect($user->hasPastDueSubscription())->toBeTrue();
});

test('pricing config includes all plan details', function () {
    config(['subscriptions.enabled' => true]);

    $this->get(route('home'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('welcome')
            ->has('pricing.plans.monthly', fn ($plan) => $plan
                ->has('name')
                ->where('price', 8.99)
                ->where('original_price', null)
                ->where('stripe_lookup_key', 'whisper_pro_monthly_high')
                ->where('billing_period', 'month')
                // What ships: every plan starts with a free trial, so the
                // checkout takes nothing today.
                ->where('trial_days', 7)
                ->has('features')
            )
            ->has('pricing.plans.yearly', fn ($plan) => $plan
                ->has('name')
                ->where('price', 53.94)
                ->where('original_price', 107.88)
                ->where('stripe_lookup_key', 'whisper_pro_yearly_high')
                ->where('billing_period', 'year')
                ->where('trial_days', 14)
                ->has('features')
            )
            ->has('pricing.promo', fn ($promo) => $promo
                ->has('enabled')
                ->has('code')
                ->has('description')
                ->has('badge')
            )
        );
});

test('the landing pricing lists custom dashboards with AI-built widgets as a paid benefit on both tiers', function () {
    config(['subscriptions.enabled' => true, 'subscriptions.latam_pricing' => true]);

    $listsDashboards = fn ($features) => collect($features)->contains('Custom dashboards with AI-built widgets');

    $this->get(route('home'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('welcome')
            ->where('pricing.plans.monthly.features', $listsDashboards)
            ->where('pricing.plans.yearly.features', $listsDashboards)
            ->where('pricing.latam.plans.monthly.features', $listsDashboards)
            ->where('pricing.latam.plans.yearly.features', $listsDashboards)
        );
});

test('users without bank connections can access protected routes after seeing paywall', function () {
    $user = User::factory()->onboarded()->create(['paywall_seen_at' => now()]);

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertOk();
});

test('users with a bank connection are redirected to paywall', function () {
    $user = User::factory()->onboarded()->create();
    BankingConnection::factory()->for($user)->create();

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertRedirect(route('subscribe'));
});

test('paywall shows canUseFreePlan true when no bank is connected', function () {
    $user = User::factory()->onboarded()->create();

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('subscription/paywall')
            ->where('canUseFreePlan', true)
        );
});

test('paywall shows canUseFreePlan false when user has a bank connection', function () {
    $user = User::factory()->onboarded()->create();
    BankingConnection::factory()->for($user)->create();

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('subscription/paywall')
            ->where('canUseFreePlan', false)
            ->where('canManageConnectionsForFreePlan', false)
        );
});

test('users whose ai consent was used under a plan are forced to the paywall even after seeing it', function () {
    $user = User::factory()->onboarded()->create(['paywall_seen_at' => now()]);
    $user->recordAiConsent();
    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_ai_consent_lapsed123',
        'stripe_status' => 'canceled',
        'stripe_price' => 'price_test123',
        'ends_at' => now()->subDay(),
    ]);

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertRedirect(route('subscribe'));
    $this->get(route('accounts.list'))->assertRedirect(route('subscribe'));
});

test('paywall shows canUseFreePlan false when ai consent was used under a plan', function () {
    $user = User::factory()->onboarded()->create();
    $user->recordAiConsent();
    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_ai_consent_free_plan123',
        'stripe_status' => 'canceled',
        'stripe_price' => 'price_test123',
        'ends_at' => now()->subDay(),
    ]);

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('subscription/paywall')
            ->where('canUseFreePlan', false)
        );
});

/*
 * The gate records the AI consent when the checkout *starts* — the reader has
 * read the row and pressed the button by then. Someone who closes Stripe at the
 * card form has consented to nothing that ever ran, because every AI path
 * checks the plan first, and counting it stranded them: no free plan on the
 * paywall, and `canEscapeToFreePlan()` withheld for the first hours after
 * onboarding, so there was no way out of it at all.
 */
test('abandoning the checkout does not cost the reader the free plan', function () {
    $user = User::factory()->onboarded()->create();
    $user->recordAiConsent();

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('subscription/paywall')
            ->where('canUseFreePlan', true)
        );

    // The paywall stamps itself as seen for anyone it offers the free plan to,
    // so the middleware lets them through from here on.
    $this->get(route('dashboard'))->assertOk();
});

test('the free plan confirmation has nothing to take from an abandoned checkout', function () {
    $user = User::factory()->onboarded()->create(['onboarded_at' => now()->subDay()]);
    $user->recordAiConsent();

    $this->actingAs($user)
        ->get(route('subscribe.free-plan.confirm'))
        ->assertRedirect(route('dashboard'));
});

test('subscribed users with active ai consent can access protected routes', function () {
    $user = User::factory()->onboarded()->create();
    $user->recordAiConsent();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_ai_consent_test123',
        'stripe_status' => 'active',
        'stripe_price' => 'price_test123',
    ]);

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertOk();
});

test('revoking ai consent lets users fall back to the free plan', function () {
    $user = User::factory()->onboarded()->create(['paywall_seen_at' => now()]);
    $user->recordAiConsent();
    $user->revokeAiConsent();

    $this->actingAs($user);

    $this->get(route('dashboard'))->assertOk();
});

test('taxRates returns configured stripe tax rate ids', function () {
    config(['subscriptions.tax_rates' => ['txr_test_1', 'txr_test_2']]);

    $user = User::factory()->create();

    expect($user->taxRates())->toBe(['txr_test_1', 'txr_test_2']);
});

test('billing portal creates stripe customer when user has no stripe id', function () {
    $user = Mockery::mock(User::class)->shouldIgnoreMissing();
    $user->shouldReceive('isDemoAccount')->andReturn(false);
    $user->shouldReceive('hasStripeId')->once()->andReturn(false);
    $user->shouldReceive('createAsStripeCustomer')->once();
    $user->shouldReceive('redirectToBillingPortal')
        ->with(route('settings.billing'))
        ->once()
        ->andReturn(new RedirectResponse(route('settings.billing')));

    $this->withoutMiddleware(HandleInertiaRequests::class);
    $this->actingAs($user);

    $this->get(route('settings.billing.portal'))->assertRedirect();
});

test('billing portal skips stripe customer creation when user already has a stripe id', function () {
    $user = Mockery::mock(User::class)->shouldIgnoreMissing();
    $user->shouldReceive('isDemoAccount')->andReturn(false);
    $user->shouldReceive('hasStripeId')->once()->andReturn(true);
    $user->shouldNotReceive('createAsStripeCustomer');
    $user->shouldReceive('redirectToBillingPortal')
        ->with(route('settings.billing'))
        ->once()
        ->andReturn(new RedirectResponse(route('settings.billing')));

    $this->withoutMiddleware(HandleInertiaRequests::class);
    $this->actingAs($user);

    $this->get(route('settings.billing.portal'))->assertRedirect();
});

test('checkout charges the price behind the plan config lookup key', function () {
    // The price experiment used to pick this key from the user's stored arm. With
    // one canonical price it comes straight from config, so no cookie, query
    // string or other client-supplied value can steer what Stripe charges.
    Cache::put('stripe_price_id:whisper_pro_yearly_high', 'price_yearly_high', now()->addHour());

    $checkout = Mockery::mock(Checkout::class);
    $checkout->shouldReceive('toResponse')->andReturn(new RedirectResponse('https://stripe.test/session'));

    $builder = Mockery::mock(SubscriptionBuilder::class)->shouldIgnoreMissing();
    $builder->shouldReceive('checkout')->once()->andReturn($checkout);

    $user = Mockery::mock(User::class)->shouldIgnoreMissing();
    $user->shouldReceive('hasVerifiedEmail')->andReturn(true);
    $user->shouldReceive('hasProPlan')->andReturn(false);
    $user->shouldReceive('newSubscription')
        ->once()
        ->with('default', 'price_yearly_high')
        ->andReturn($builder);

    $this->withoutMiddleware(HandleInertiaRequests::class);
    $this->actingAs($user);

    $this->withCookie('price_arm', 'control')
        ->get(route('subscribe.checkout', ['plan' => 'yearly']))
        ->assertRedirect();
});

test('checkout applies each plan its own trial days', function (string $planKey, int $trialDays) {
    config([
        "subscriptions.plans.{$planKey}.trial_days" => $trialDays,
        "subscriptions.plans.{$planKey}.stripe_lookup_key" => 'test_lookup',
    ]);
    Cache::put('stripe_price_id:test_lookup', 'price_test', now()->addHour());

    $checkout = Mockery::mock(Checkout::class);
    $checkout->shouldReceive('toResponse')->andReturn(new RedirectResponse('https://stripe.test/session'));

    $builder = Mockery::mock(SubscriptionBuilder::class);
    $builder->shouldReceive('allowPromotionCodes')->once()->andReturnSelf();
    // Whole days still left, not an instant exactly N days out: Stripe's
    // checkout prints the floor of what remains when the page renders, so a
    // trial that expires to the second reads one day short of the one sold.
    $builder->shouldReceive('trialUntil')
        ->once()
        ->with(Mockery::on(fn ($trialEnd) => now()->diffInDays($trialEnd, absolute: false) >= $trialDays))
        ->andReturnSelf();
    $builder->shouldReceive('checkout')->once()->andReturn($checkout);

    $user = Mockery::mock(User::class)->shouldIgnoreMissing();
    $user->shouldReceive('hasVerifiedEmail')->andReturn(true);
    $user->shouldReceive('hasProPlan')->andReturn(false);
    $user->shouldReceive('newSubscription')
        ->once()
        ->with('default', 'price_test')
        ->andReturn($builder);

    $this->withoutMiddleware(HandleInertiaRequests::class);
    $this->actingAs($user);

    $this->get(route('subscribe.checkout', ['plan' => $planKey]))->assertRedirect();
})->with([
    'monthly' => ['monthly', 7],
    'yearly' => ['yearly', 14],
]);

test('checkout tags the subscription with a valid upsell source', function (string $source) {
    config([
        'subscriptions.plans.monthly.trial_days' => 0,
        'subscriptions.plans.monthly.stripe_lookup_key' => 'test_monthly_lookup',
    ]);
    Cache::put('stripe_price_id:test_monthly_lookup', 'price_test_monthly', now()->addHour());

    $checkout = Mockery::mock(Checkout::class);
    $checkout->shouldReceive('toResponse')->andReturn(new RedirectResponse('https://stripe.test/session'));

    $builder = Mockery::mock(SubscriptionBuilder::class);
    $builder->shouldReceive('allowPromotionCodes')->once()->andReturnSelf();
    $builder->shouldReceive('withMetadata')->once()->with(['upsell_source' => $source])->andReturnSelf();
    $builder->shouldReceive('checkout')->once()->andReturn($checkout);

    $user = Mockery::mock(User::class)->shouldIgnoreMissing();
    $user->shouldReceive('hasVerifiedEmail')->andReturn(true);
    $user->shouldReceive('hasProPlan')->andReturn(false);
    $user->shouldReceive('newSubscription')
        ->once()
        ->with('default', 'price_test_monthly')
        ->andReturn($builder);

    $this->withoutMiddleware(HandleInertiaRequests::class);
    $this->actingAs($user);

    $this->get(route('subscribe.checkout', ['plan' => 'monthly', 'source' => $source]))->assertRedirect();
})->with(['connections', 'second_offer', 'paywall', 'billing', 'custom_dashboard']);

test('checkout ignores an unknown upsell source', function () {
    config([
        'subscriptions.plans.monthly.trial_days' => 0,
        'subscriptions.plans.monthly.stripe_lookup_key' => 'test_monthly_lookup',
    ]);
    Cache::put('stripe_price_id:test_monthly_lookup', 'price_test_monthly', now()->addHour());

    $checkout = Mockery::mock(Checkout::class);
    $checkout->shouldReceive('toResponse')->andReturn(new RedirectResponse('https://stripe.test/session'));

    $builder = Mockery::mock(SubscriptionBuilder::class);
    $builder->shouldReceive('allowPromotionCodes')->once()->andReturnSelf();
    $builder->shouldNotReceive('withMetadata');
    $builder->shouldReceive('checkout')->once()->andReturn($checkout);

    $user = Mockery::mock(User::class)->shouldIgnoreMissing();
    $user->shouldReceive('hasVerifiedEmail')->andReturn(true);
    $user->shouldReceive('hasProPlan')->andReturn(false);
    $user->shouldReceive('newSubscription')
        ->once()
        ->with('default', 'price_test_monthly')
        ->andReturn($builder);

    $this->withoutMiddleware(HandleInertiaRequests::class);
    $this->actingAs($user);

    $this->get(route('subscribe.checkout', ['plan' => 'monthly', 'source' => 'bogus']))->assertRedirect();
});

test('checkout applies lead promotion code without allowing manual promotion codes', function () {
    config([
        'subscriptions.plans.monthly.trial_days' => 0,
        'subscriptions.plans.monthly.stripe_lookup_key' => 'test_monthly_lookup',
    ]);
    Cache::put('stripe_price_id:test_monthly_lookup', 'price_test_monthly', now()->addHour());

    $promotionCodeService = Mockery::mock(PromotionCodeService::class);
    $promotionCodeService->shouldReceive('all')
        ->once()
        ->with([
            'code' => 'WM-LEAD',
            'active' => true,
            'limit' => 1,
        ])
        ->andReturn((object) ['data' => [(object) ['id' => 'promo_lead']]]);

    $stripeClient = Mockery::mock(StripeClient::class);
    $stripeClient->promotionCodes = $promotionCodeService;

    app()->bind(StripeClient::class, fn (): StripeClient => $stripeClient);

    $checkout = Mockery::mock(Checkout::class);
    $checkout->shouldReceive('toResponse')->andReturn(new RedirectResponse('https://stripe.test/session'));

    $builder = Mockery::mock(SubscriptionBuilder::class);
    $builder->shouldReceive('withPromotionCode')->once()->with('promo_lead')->andReturnSelf();
    $builder->shouldNotReceive('allowPromotionCodes');
    $builder->shouldNotReceive('trialDays');
    $builder->shouldReceive('checkout')->once()->andReturn($checkout);

    $user = Mockery::mock(User::class)->shouldIgnoreMissing();
    $user->shouldReceive('getAttribute')->with('email')->andReturn('lead@example.com');
    $user->shouldReceive('hasVerifiedEmail')->andReturn(true);
    $user->shouldReceive('hasProPlan')->andReturn(false);
    $user->shouldReceive('newSubscription')
        ->once()
        ->with('default', 'price_test_monthly')
        ->andReturn($builder);

    UserLead::factory()->create([
        'email' => 'lead@example.com',
        'promo_code_monthly' => 'WM-LEAD',
    ]);

    $this->withoutMiddleware(HandleInertiaRequests::class);
    $this->actingAs($user);

    $this->get(route('subscribe.checkout', ['plan' => 'monthly']))->assertRedirect();
});

test('checkout skips trial days when configured to zero', function () {
    config([
        'subscriptions.plans.monthly.trial_days' => 0,
        'subscriptions.plans.monthly.stripe_lookup_key' => 'test_monthly_lookup',
    ]);
    Cache::put('stripe_price_id:test_monthly_lookup', 'price_test_monthly', now()->addHour());

    $checkout = Mockery::mock(Checkout::class);
    $checkout->shouldReceive('toResponse')->andReturn(new RedirectResponse('https://stripe.test/session'));

    $builder = Mockery::mock(SubscriptionBuilder::class);
    $builder->shouldReceive('allowPromotionCodes')->once()->andReturnSelf();
    $builder->shouldNotReceive('trialDays');
    $builder->shouldReceive('checkout')->once()->andReturn($checkout);

    $user = Mockery::mock(User::class)->shouldIgnoreMissing();
    $user->shouldReceive('hasVerifiedEmail')->andReturn(true);
    $user->shouldReceive('hasProPlan')->andReturn(false);
    $user->shouldReceive('newSubscription')
        ->once()
        ->with('default', 'price_test_monthly')
        ->andReturn($builder);

    $this->withoutMiddleware(HandleInertiaRequests::class);
    $this->actingAs($user);

    $this->get(route('subscribe.checkout', ['plan' => 'monthly']))->assertRedirect();
});

test('the free plan door stays shut for the first hours after onboarding', function () {
    $user = User::factory()->onboarded()->create(['onboarded_at' => now()->subHour()]);
    BankingConnection::factory()->for($user)->create();

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->where('canUseFreePlan', false)
            ->where('canEscapeToFreePlan', false)
        );
});

test('the free plan door opens once the delay after onboarding has passed', function () {
    $user = User::factory()->onboarded()->create(['onboarded_at' => now()->subHours(4)]);
    BankingConnection::factory()->for($user)->create();

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page->where('canEscapeToFreePlan', true));
});

test('a user who never finished onboarding is not offered the free plan door', function () {
    $user = User::factory()->notOnboarded()->create();
    BankingConnection::factory()->for($user)->create();

    $this->actingAs($user);

    $this->get(route('subscribe'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page->where('canEscapeToFreePlan', false));

    $this->post(route('subscribe.free-plan'))->assertForbidden();
});

test('choosing the free plan disconnects every bank and revokes ai consent', function () {
    $provider = Mockery::mock(BankingProviderInterface::class);
    $provider->shouldReceive('revokeSession')->twice();
    $this->app->instance(BankingProviderInterface::class, $provider);

    $user = User::factory()->onboarded()->create(['onboarded_at' => now()->subHours(4)]);
    $user->recordAiConsent();

    $connections = BankingConnection::factory()->count(2)->for($user)->create();
    $account = Account::factory()->for($user)->create([
        'banking_connection_id' => $connections->first()->id,
        'currency_code' => 'EUR',
    ]);
    Transaction::factory()->count(3)->for($user)->for($account)->create();

    $this->actingAs($user);

    $this->post(route('subscribe.free-plan'))->assertRedirect(route('dashboard'));

    expect($user->fresh()->bankingConnections()->exists())->toBeFalse();
    expect($user->fresh()->hasActiveAiConsent())->toBeFalse();
    expect($user->fresh()->paywall_seen_at)->not->toBeNull();

    // The paid features stop, the data does not go anywhere.
    expect($account->fresh()->banking_connection_id)->toBeNull();
    expect($user->transactions()->count())->toBe(3);
    expect($user->accounts()->count())->toBe(1);

    $connections->each(function (BankingConnection $connection): void {
        expect(BankingConnection::withTrashed()->find($connection->id))
            ->status->toBe(BankingConnectionStatus::Revoked)
            ->deleted_at->not->toBeNull();
    });
});

test('choosing the free plan lets the user past the paywall middleware', function () {
    $provider = Mockery::mock(BankingProviderInterface::class);
    $provider->shouldReceive('revokeSession')->once();
    $this->app->instance(BankingProviderInterface::class, $provider);

    $user = User::factory()->onboarded()->create(['onboarded_at' => now()->subHours(4)]);
    BankingConnection::factory()->for($user)->create();

    $this->actingAs($user);

    $this->post(route('subscribe.free-plan'))->assertRedirect(route('dashboard'));

    // Without `paywall_seen_at` being stamped by the endpoint this bounces
    // straight back to the paywall the user just left.
    $this->get(route('dashboard'))->assertOk();
});

test('the free plan endpoint refuses to run while the delay is still on', function () {
    $user = User::factory()->onboarded()->create(['onboarded_at' => now()->subHour()]);
    BankingConnection::factory()->for($user)->create();

    $this->actingAs($user);

    $this->post(route('subscribe.free-plan'))->assertForbidden();

    expect($user->fresh()->bankingConnections()->exists())->toBeTrue();
});

test('guests cannot choose the free plan', function () {
    $this->post(route('subscribe.free-plan'))->assertRedirect(route('register'));
});

test('a subscriber cannot choose the free plan', function () {
    $user = User::factory()->onboarded()->create(['onboarded_at' => now()->subHours(4)]);
    BankingConnection::factory()->for($user)->create();

    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_free_plan_guard_test123',
        'stripe_status' => 'active',
        'stripe_price' => 'price_test123',
    ]);

    $this->actingAs($user);

    $this->post(route('subscribe.free-plan'))->assertForbidden();

    expect($user->fresh()->bankingConnections()->exists())->toBeTrue();
});

test('the free plan endpoint is off when subscriptions are disabled', function () {
    config(['subscriptions.enabled' => false]);

    $user = User::factory()->onboarded()->create(['onboarded_at' => now()->subHours(4)]);
    BankingConnection::factory()->for($user)->create();

    $this->actingAs($user);

    $this->post(route('subscribe.free-plan'))->assertForbidden();

    expect($user->fresh()->bankingConnections()->exists())->toBeTrue();
});

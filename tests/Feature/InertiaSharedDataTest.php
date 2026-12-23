<?php

use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Features\Forecast;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\BankingConnection;
use App\Models\FailedInvoice;
use App\Models\User;
use Inertia\Testing\AssertableInertia as Assert;
use Laravel\Pennant\Feature;

use function Pest\Laravel\actingAs;

test('guests receive null auth user in shared props', function () {
    $response = $this->withoutVite()->get(route('home'));

    $response->assertInertia(fn (Assert $page) => $page
        ->where('auth.user', null)
    );
});

test('authenticated users receive auth user in shared props', function () {
    $user = User::factory()->create(['timezone' => 'Europe/Madrid']);

    $response = actingAs($user)->withoutVite()->get(route('home'));

    $response->assertInertia(fn (Assert $page) => $page
        ->where('auth.user.id', $user->id)
        ->where('auth.user.email', $user->email)
        ->where('auth.user.timezone', 'Europe/Madrid')
    );
});

test('shared auth user does not expose sensitive fields', function () {
    $user = User::factory()->onboarded()->create([
        'stripe_id' => 'cus_test123',
        'pm_type' => 'card',
        'pm_last_four' => '4242',
        'trial_ends_at' => now()->addDays(7),
    ]);

    $response = actingAs($user)->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page
        ->where('auth.user.email', $user->email)
        ->missing('auth.user.stripe_id')
        ->missing('auth.user.pm_type')
        ->missing('auth.user.pm_last_four')
        ->missing('auth.user.trial_ends_at')
        ->missing('auth.user.password')
        ->missing('auth.user.two_factor_secret')
        ->missing('auth.user.two_factor_recovery_codes')
        ->missing('auth.user.remember_token')
    );
});

test('shared feature flags do not include coinbase flag', function () {
    $response = $this->withoutVite()->get(route('home'));

    $props = $response->viewData('page')['props'];

    expect($props['features'])->toBe([
        'cashflow' => true,
        'fullImport' => false,
        'fullImportSettings' => false,
        'forecast' => false,
    ]);
});

test('shared feature flags no longer carry the custom dashboards, broker imports or recurring charges flags', function () {
    $user = User::factory()->onboarded()->create();

    actingAs($user)->withoutVite()->get(route('dashboard'))
        ->assertInertia(fn (Assert $page) => $page
            ->has('features.cashflow')
            ->missing('features.customDashboards')
            ->missing('features.brokerImports')
            ->missing('features.recurringInTransactions')
        );
});

test('authenticated users receive subscription payment issue when subscription is past due', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->onboarded()->create();
    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_past_due_test123',
        'stripe_status' => 'past_due',
        'stripe_price' => 'price_test123',
    ]);

    $response = actingAs($user)->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page
        ->where('subscriptionPaymentIssue.status', 'past_due')
        ->where('subscriptionPaymentIssue.action_url', route('settings.billing.portal', ['flow' => 'payment_method_update']))
    );
});

test('a payment the bank holds for 3D Secure asks to confirm it on the payment page', function (string $status) {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->onboarded()->create();
    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_requires_action',
        'stripe_status' => $status,
        'stripe_price' => 'price_test123',
    ]);
    FailedInvoice::factory()->awaitingConfirmation('pi_confirm_me')->create([
        'user_id' => $user->id,
        'stripe_subscription_id' => 'sub_requires_action',
    ]);

    $confirmationUrl = route('cashier.payment', ['id' => 'pi_confirm_me', 'redirect' => route('settings.billing')]);

    // The billing page, as an incomplete subscription is sent to the paywall elsewhere.
    $response = actingAs($user)->withoutVite()->get(route('settings.billing'));

    $response->assertInertia(fn (Assert $page) => $page
        ->where('subscriptionPaymentIssue.status', 'requires_action')
        ->where('subscriptionPaymentIssue.action_url', $confirmationUrl)
        // The billing page's own alert offers the same confirmation.
        ->where('paymentConfirmationUrl', $confirmationUrl)
    );
})->with(['past_due', 'incomplete']);

test('a confirmation that was settled falls back to the past-due banner', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->onboarded()->create();
    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_requires_action',
        'stripe_status' => 'past_due',
        'stripe_price' => 'price_test123',
    ]);
    FailedInvoice::factory()->awaitingConfirmation()->resolved()->create([
        'user_id' => $user->id,
        'stripe_subscription_id' => 'sub_requires_action',
    ]);

    $response = actingAs($user)->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page
        ->where('subscriptionPaymentIssue.status', 'past_due')
    );
});

test('authenticated users do not receive subscription payment issue when subscription is active', function () {
    config(['subscriptions.enabled' => true]);

    $user = User::factory()->onboarded()->create();
    $user->subscriptions()->create([
        'type' => 'default',
        'stripe_id' => 'sub_active_test123',
        'stripe_status' => 'active',
        'stripe_price' => 'price_test123',
    ]);

    $response = actingAs($user)->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page
        ->where('subscriptionPaymentIssue', null)
    );
});

test('bank connection issues list expired and stuck connections with a way to reconnect', function () {
    $user = User::factory()->onboarded()->create();
    $consentLapsed = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Santander',
        'status' => BankingConnectionStatus::Active,
        'valid_until' => now()->subDay(),
    ]);
    $flaggedExpired = BankingConnection::factory()->expired()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'BBVA',
    ]);
    $outOfRetries = BankingConnection::factory()->error()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'ING',
        'valid_until' => now()->addMonth(),
        'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES + 1,
    ]);
    $apiKeyFailed = BankingConnection::factory()->kraken()->error()->create([
        'user_id' => $user->id,
        'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES,
    ]);

    $response = actingAs($user)->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page
        ->has('bankConnectionIssues', 4)
        ->where('bankConnectionIssues.0.id', $flaggedExpired->id)
        ->where('bankConnectionIssues.0.reason', 'consent_expired')
        ->where('bankConnectionIssues.0.action', 'reconnect')
        ->where('bankConnectionIssues.1.id', $outOfRetries->id)
        ->where('bankConnectionIssues.1.reason', 'auth_failed')
        ->where('bankConnectionIssues.1.action', 'reconnect')
        ->where('bankConnectionIssues.1.reconnect_url', route('open-banking.reconnect', $outOfRetries))
        ->where('bankConnectionIssues.2.id', $apiKeyFailed->id)
        ->where('bankConnectionIssues.2.aspsp_name', 'Kraken')
        ->where('bankConnectionIssues.2.provider', 'kraken')
        ->where('bankConnectionIssues.2.reason', 'sync_failing')
        ->where('bankConnectionIssues.2.action', 'update_credentials')
        ->where('bankConnectionIssues.2.reconnect_url', null)
        ->where('bankConnectionIssues.3.id', $consentLapsed->id)
        ->where('bankConnectionIssues.3.aspsp_name', 'Santander')
        ->where('bankConnectionIssues.3.reason', 'consent_expired')
        ->where('bankConnectionIssues.3.reconnect_url', route('open-banking.reconnect', $consentLapsed))
    );
});

test('bank connection issues bring back a broken connection whose reconnect was left at the bank', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->expired()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'N26',
        'action_required_reason' => BankingConnectionActionReason::ConsentExpired,
    ]);
    // What starting the reconnect does before sending the user to the bank.
    $connection->update(['status' => BankingConnectionStatus::Pending]);

    actingAs($user)->withoutVite()->get(route('dashboard'))
        ->assertInertia(fn (Assert $page) => $page->has('bankConnectionIssues', 0));

    $this->travel(BankingConnection::ABANDONED_RECONNECT_GRACE_MINUTES)->minutes();

    $response = actingAs($user)->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page
        ->has('bankConnectionIssues', 1)
        ->where('bankConnectionIssues.0.id', $connection->id)
        ->where('bankConnectionIssues.0.reason', 'consent_expired')
        ->where('bankConnectionIssues.0.reconnect_url', route('open-banking.reconnect', $connection))
    );
});

test('an errored bank connection whose consent has also lapsed reads as expired', function () {
    $user = User::factory()->onboarded()->create();
    BankingConnection::factory()->error()->create([
        'user_id' => $user->id,
        'valid_until' => now()->subDay(),
    ]);

    actingAs($user)->withoutVite()->get(route('dashboard'))
        ->assertInertia(fn (Assert $page) => $page
            ->has('bankConnectionIssues', 1)
            ->where('bankConnectionIssues.0.reason', 'consent_expired')
        );
});

test('bank connection issues leave out healthy, recovering, unfinished and disconnected connections', function () {
    $user = User::factory()->onboarded()->create();
    BankingConnection::factory()->create([
        'user_id' => $user->id,
        'valid_until' => now()->addDay(),
    ]);
    BankingConnection::factory()->error()->create([
        'user_id' => $user->id,
        'valid_until' => now()->addMonth(),
        'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES - 1,
    ]);
    BankingConnection::factory()->revoked()->create([
        'user_id' => $user->id,
        'valid_until' => now()->subDay(),
    ]);
    BankingConnection::factory()->pending()->create(['user_id' => $user->id]);
    BankingConnection::factory()->awaitingMapping()->create(['user_id' => $user->id]);

    $response = actingAs($user)->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page->has('bankConnectionIssues', 0));
});

test('bank connection issues never include another user\'s connections', function () {
    $user = User::factory()->onboarded()->create();
    BankingConnection::factory()->expired()->create();
    BankingConnection::factory()->error()->create([
        'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES + 1,
    ]);

    $response = actingAs($user)->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page->has('bankConnectionIssues', 0));
});

test('authenticated users receive their banking connections in shared props', function () {
    $user = User::factory()->onboarded()->create();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Bankinter',
        'status' => BankingConnectionStatus::Active,
    ]);

    $response = actingAs($user)->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page
        ->has('bankingConnections', 1)
        ->where('bankingConnections.0.id', $connection->id)
        ->where('bankingConnections.0.aspsp_name', 'Bankinter')
        ->where('bankingConnections.0.provider', $connection->provider->value)
        ->where('bankingConnections.0.status', 'active')
    );
});

test('shared currency options split profile and account currencies', function () {
    $response = $this->withoutVite()->get(route('home'));

    $response->assertInertia(fn (Assert $page) => $page
        ->where('currencies.profile.0.code', 'USD')
        ->where('currencies.accounts.0.code', 'USD')
    );

    $props = $response->viewData('page')['props'];

    expect(collect($props['currencies']['profile'])->pluck('code'))->toContain('ARS');
    expect(collect($props['currencies']['profile'])->pluck('code'))->not->toContain('BTC');
    expect(collect($props['currencies']['accounts'])->pluck('code'))->toContain('BTC');
    expect(collect($props['currencies']['profile'])->pluck('code'))->toContain('CZK');
    expect(collect($props['currencies']['accounts'])->pluck('code'))->toContain('CZK');
});

test('shares whether AI import mapping is enabled for the user', function (bool $enabled) {
    config()->set('ai_import_mapping.enabled', $enabled);
    config()->set('services.typesafe.enabled', true);

    $response = actingAs(User::factory()->onboarded()->create())->withoutVite()->get(route('dashboard'));

    $response->assertInertia(fn (Assert $page) => $page->where('aiImportMappingEnabled', $enabled));
})->with([true, false]);

test('guests never get AI import mapping', function () {
    $response = $this->withoutVite()->get(route('home'));

    $response->assertInertia(fn (Assert $page) => $page->where('aiImportMappingEnabled', false));
});

test('shared feature flags reflect the forecast flag per user', function (bool $active) {
    $user = User::factory()->onboarded()->create();

    if ($active) {
        Feature::for($user)->activate(Forecast::class);
    }

    actingAs($user)->withoutVite()->get(route('dashboard'))
        ->assertInertia(fn (Assert $page) => $page
            ->where('features.forecast', $active)
        );
})->with(['active' => true, 'inactive' => false]);

test('the forecast flag is off for a user nobody enabled it for', function () {
    $other = User::factory()->onboarded()->create();
    Feature::for($other)->activate(Forecast::class);

    actingAs(User::factory()->onboarded()->create())->withoutVite()->get(route('dashboard'))
        ->assertInertia(fn (Assert $page) => $page
            ->where('features.forecast', false)
        );
});

test('guests never get the forecast flag, even with the null scope active', function () {
    Feature::for(null)->activate(Forecast::class);

    $this->withoutVite()->get(route('home'))
        ->assertInertia(fn (Assert $page) => $page
            ->where('features.forecast', false)
        );
});

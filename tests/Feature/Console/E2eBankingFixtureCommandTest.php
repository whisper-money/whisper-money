<?php

use App\Enums\BankingConnectionStatus;
use App\Models\Account;
use App\Models\BankingConnection;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\Hash;

use function Pest\Laravel\artisan;

/*
 * `e2e:banking-fixture {seed|inspect|expire} {email?}`: the fixtures the live
 * Enable Banking e2e script drives. Everything it prints is JSON, since the
 * script parses it.
 */

/**
 * Run the command and decode the JSON it printed.
 *
 * @return array<string, mixed>
 */
function e2eBankingFixture(array $arguments, int $exitCode = 0): array
{
    $status = Artisan::call('e2e:banking-fixture', $arguments);

    expect($status)->toBe($exitCode);

    return json_decode(Artisan::output(), true, flags: JSON_THROW_ON_ERROR);
}

it('seeds a subscribed onboarding user and a subscribed onboarded user, both able to log in', function () {
    $output = e2eBankingFixture(['action' => 'seed']);

    expect($output)->toBe([
        'onboarding' => ['email' => 'e2e-onboarding@example.test', 'password' => 'password'],
        'settings' => ['email' => 'e2e-settings@example.test', 'password' => 'password'],
    ]);

    $onboarding = User::query()->firstWhere('email', 'e2e-onboarding@example.test');
    $settings = User::query()->firstWhere('email', 'e2e-settings@example.test');

    expect($onboarding->onboarded_at)->toBeNull()
        ->and($settings->onboarded_at)->not->toBeNull();

    foreach ([$onboarding, $settings] as $user) {
        expect(Hash::check('password', $user->password))->toBeTrue()
            ->and($user->email_verified_at)->not->toBeNull()
            ->and($user->two_factor_secret)->toBeNull()
            ->and($user->two_factor_confirmed_at)->toBeNull()
            ->and($user->subscriptions()->sole()->only(['type', 'stripe_id', 'stripe_status', 'stripe_price', 'quantity']))
            ->toBe([
                'type' => 'default',
                'stripe_id' => 'sub_e2e_'.$user->id,
                'stripe_status' => 'active',
                'stripe_price' => 'price_e2e',
                'quantity' => 1,
            ]);
    }
});

it('reseeds the same users from a clean slate, restoring a deleted one', function () {
    e2eBankingFixture(['action' => 'seed']);

    $settings = User::query()->firstWhere('email', 'e2e-settings@example.test');
    $connection = BankingConnection::factory()->create(['user_id' => $settings->id]);
    Account::factory()->create(['user_id' => $settings->id, 'banking_connection_id' => $connection->id]);
    $settings->forceFill(['password' => Hash::make('changed')])->save();
    $settings->delete();

    e2eBankingFixture(['action' => 'seed']);

    $reseeded = User::query()->firstWhere('email', 'e2e-settings@example.test');

    expect($reseeded->id)->toBe($settings->id)
        ->and(Hash::check('password', $reseeded->password))->toBeTrue()
        ->and($reseeded->accounts()->count())->toBe(0)
        ->and($reseeded->bankingConnections()->count())->toBe(0)
        ->and($reseeded->subscriptions()->count())->toBe(1)
        ->and(User::withTrashed()->where('email', 'e2e-settings@example.test')->count())->toBe(1);
});

it('inspects the latest connection of a user', function () {
    $user = User::factory()->create(['email' => 'e2e-settings@example.test']);
    BankingConnection::factory()->create(['user_id' => $user->id, 'created_at' => now()->subDay()]);
    $latest = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Banco Uno',
        'status' => BankingConnectionStatus::Active,
        'valid_until' => '2027-03-01 10:00:00',
    ]);
    $linked = Account::factory()->create(['user_id' => $user->id, 'banking_connection_id' => $latest->id, 'external_account_id' => 'ext-1']);
    Account::factory()->create(['user_id' => $user->id, 'banking_connection_id' => $latest->id, 'external_account_id' => null]);
    Transaction::factory()->count(2)->create(['user_id' => $user->id, 'account_id' => $linked->id]);

    expect(e2eBankingFixture(['action' => 'inspect', 'email' => 'e2e-settings@example.test']))->toBe([
        'connection' => [
            'id' => $latest->id,
            'status' => 'active',
            'aspsp_name' => 'Banco Uno',
            'session_id' => true,
            'valid_until' => $latest->fresh()->valid_until->toIso8601String(),
            'accounts_count' => 2,
            'accounts_without_external_id' => 1,
            'transactions_count' => 2,
        ],
    ]);
});

it('inspects nothing for a user without connections or an unknown email', function (?string $email) {
    User::factory()->create(['email' => 'e2e-settings@example.test']);

    expect(e2eBankingFixture(array_filter(['action' => 'inspect', 'email' => $email])))->toBe(['connection' => null]);
})->with([
    'no connection' => ['e2e-settings@example.test'],
    'unknown email' => ['nobody@example.test'],
    'no email' => [null],
]);

it('expires the latest connection', function () {
    $this->freezeTime();
    $user = User::factory()->create(['email' => 'e2e-settings@example.test']);
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);

    expect(e2eBankingFixture(['action' => 'expire', 'email' => 'e2e-settings@example.test']))->toBe(['expired' => $connection->id]);

    $connection->refresh();

    expect($connection->status)->toBe(BankingConnectionStatus::Expired)
        ->and($connection->valid_until->toDateTimeString())->toBe(now()->subDay()->toDateTimeString());
});

it('fails to expire when the user has no connection', function () {
    artisan('e2e:banking-fixture', ['action' => 'expire', 'email' => 'nobody@example.test'])
        ->expectsOutput('No connection found for nobody@example.test')
        ->assertFailed();
});

it('fails on an unknown action', function () {
    artisan('e2e:banking-fixture', ['action' => 'wipe'])
        ->expectsOutput('Unknown action. Use one of: seed, inspect, expire.')
        ->assertFailed();
});

it('refuses to run outside local and testing', function () {
    app()->detectEnvironment(fn (): string => 'production');

    artisan('e2e:banking-fixture', ['action' => 'seed'])
        ->expectsOutput('e2e:banking-fixture is only available in local/testing environments.')
        ->assertFailed();

    expect(User::query()->where('email', 'e2e-onboarding@example.test')->exists())->toBeFalse();
});

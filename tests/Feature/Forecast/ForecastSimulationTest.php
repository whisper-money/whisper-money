<?php

use App\Enums\AccountType;
use App\Enums\ForecastFrequency;
use App\Features\Forecast;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\ForecastItem;
use App\Models\Space;
use App\Models\User;
use Inertia\Testing\AssertableInertia as Assert;
use Laravel\Pennant\Feature;

/**
 * Simulating a line on the forecast: a checking account with 3,000 and an
 * index fund with 50,000 on 26 Nov 2026, and the user thinking of moving
 * 1,000 a month from the first to the second from 1 Dec.
 */
beforeEach(function () {
    $this->travelTo('2026-11-26 12:00:00');
    config(['subscriptions.enabled' => true]);

    $this->user = User::factory()->onboarded()->paywallSeen()->subscribed()->create(['currency_code' => 'EUR']);
    Feature::for($this->user)->activate(Forecast::class);

    $this->checking = simulationAccount($this->user, 'Payroll', AccountType::Checking, 300000);
    $this->fund = simulationAccount($this->user, 'Index funds', AccountType::Investment, 5000000);
    $this->from = route('forecast.index', ['account' => 'all']);
    $this->transfer = [
        'type' => 'transfer',
        'account_id' => $this->checking->id,
        'destination_account_id' => $this->fund->id,
        'amount' => 100000,
        'date' => '2026-12-01',
        'frequency' => 'monthly',
    ];
});

function simulationAccount(User $user, string $name, AccountType $type, int $balance): Account
{
    $account = Account::factory()->create(['user_id' => $user->id, 'name' => $name, 'type' => $type, 'currency_code' => 'EUR']);
    AccountBalance::factory()->create(['account_id' => $account->id, 'balance_date' => '2026-11-20', 'balance' => $balance]);

    return $account;
}

it('works the whole page out with the simulated line without storing it', function () {
    $this->actingAs($this->user)->from($this->from)
        ->post(route('forecast.simulation.store'), $this->transfer)
        ->assertRedirect($this->from)
        ->assertSessionHasNoErrors();

    expect(ForecastItem::query()->count())->toBe(0);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.fields.account_id', $this->checking->id)
        ->where('simulation.fields.amount', 100000)
        ->has('simulation.accounts', 2)
        ->where('simulation.accounts.0.id', $this->checking->id)
        ->where('simulation.accounts.0.role', 'from')
        ->where('simulation.accounts.0.months.1.month', '2026-12')
        ->where('simulation.accounts.0.months.1.after', 300000 - 100000)
        ->where('simulation.accounts.0.months.12.after', 300000 - 12 * 100000)
        ->where('simulation.accounts.0.months.12.before', 300000)
        ->where('simulation.accounts.1.id', $this->fund->id)
        ->where('simulation.accounts.1.role', 'to')
        ->where('simulation.accounts.1.months.12.after', 5000000 + 12 * 100000)
        ->where('simulation.accounts.1.months.12.before', 5000000));
});

it('marks the simulated line in the plan of the account it moves', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.store'), $this->transfer);

    $this->actingAs($this->user)->get(route('forecast.index', ['account' => $this->checking->id]))
        ->assertInertia(fn (Assert $page) => $page
            ->where('forecast.plan.transfers.0.id', ForecastItem::SIMULATED_ID)
            ->where('forecast.plan.transfers.0.simulated', true));
});

it('keeps the simulated line as a line of the plan', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.store'), $this->transfer);

    $this->actingAs($this->user)->from($this->from)
        ->post(route('forecast.simulation.apply'))
        ->assertRedirect($this->from);

    $item = ForecastItem::query()->sole();

    expect($item->account_id)->toBe($this->checking->id)
        ->and($item->destination_account_id)->toBe($this->fund->id)
        ->and($item->frequency)->toBe(ForecastFrequency::Monthly)
        ->and($item->isSimulated())->toBeFalse()
        ->and($item->versions()->sole()->amount)->toBe(-100000);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page->where('simulation', null));
});

it('discards the simulation and leaves the forecast as it was', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.store'), $this->transfer);

    $this->actingAs($this->user)->from($this->from)
        ->delete(route('forecast.simulation.destroy'))
        ->assertRedirect($this->from);

    expect(ForecastItem::query()->count())->toBe(0);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page->where('simulation', null));
});

it('checks a simulation as it checks a new line', function () {
    $this->actingAs($this->user)
        ->post(route('forecast.simulation.store'), [...$this->transfer, 'amount' => 0, 'destination_account_id' => $this->checking->id])
        ->assertSessionHasErrors(['amount', 'destination_account_id']);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page->where('simulation', null));
});

it('keeps each user and space to their own simulation', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.store'), $this->transfer);

    $other = Space::factory()->create(['owner_id' => $this->user->id]);
    $this->user->forceFill(['current_space_id' => $other->id])->save();

    expect($this->user->fresh()->activeSpace()->id)->toBe($other->id);

    $this->actingAs($this->user->fresh())->get(route('forecast.index'))->assertInertia(fn (Assert $page) => $page->where('simulation', null));
});

it('leaves out a simulation whose account left the forecast and refuses to keep it', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.store'), $this->transfer);
    $this->checking->forceFill(['archived_at' => now()])->save();

    $this->actingAs($this->user)->get(route('forecast.index', ['account' => $this->fund->id]))
        ->assertInertia(fn (Assert $page) => $page->where('forecast.plan.transfers', []));

    $this->actingAs($this->user)->from($this->from)
        ->post(route('forecast.simulation.apply'))
        ->assertRedirect($this->from)
        ->assertSessionHasErrors('account_id');

    expect(ForecastItem::query()->count())->toBe(0);
});

it('has no simulation endpoint without the Forecast flag', function (string $method, string $route) {
    Feature::for($this->user)->deactivate(Forecast::class);

    $this->actingAs($this->user)->json($method, route($route), $this->transfer)->assertNotFound();
})->with([
    'simulate' => ['POST', 'forecast.simulation.store'],
    'keep' => ['POST', 'forecast.simulation.apply'],
    'discard' => ['DELETE', 'forecast.simulation.destroy'],
]);

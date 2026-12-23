<?php

use App\Enums\AccountType;
use App\Features\Forecast;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\ForecastAccountSetting;
use App\Models\ForecastItem;
use App\Models\Space;
use App\Models\User;
use Inertia\Testing\AssertableInertia as Assert;
use Laravel\Pennant\Feature;

/**
 * Simulating a change to a line the user already has: a checking account
 * with 3,000 and an index fund with 50,000 on 26 Nov 2026, 500 a month
 * moved from the first to the second from 1 Dec, and the user wondering
 * what putting in 1,000 instead would do.
 */
beforeEach(function () {
    $this->travelTo('2026-11-26 12:00:00');
    config(['subscriptions.enabled' => true]);

    $this->user = User::factory()->onboarded()->paywallSeen()->subscribed()->create(['currency_code' => 'EUR']);
    Feature::for($this->user)->activate(Forecast::class);

    $this->checking = changeAccount($this->user, 'Payroll', AccountType::Checking, 300000);
    $this->fund = changeAccount($this->user, 'Index funds', AccountType::Investment, 5000000);
    $this->from = route('forecast.index', ['account' => $this->checking->id]);

    $this->actingAs($this->user)->post(route('forecast.items.store'), [
        'type' => 'transfer',
        'name' => 'Index funds contribution',
        'account_id' => $this->checking->id,
        'destination_account_id' => $this->fund->id,
        'amount' => 50000,
        'date' => '2026-12-01',
        'frequency' => 'monthly',
    ])->assertSessionHasNoErrors();

    $this->item = ForecastItem::query()->sole();
    $this->fromJanuary = ['scope' => 'from_here', 'occurrence_date' => '2027-01-01', 'amount' => 100000];
});

function changeAccount(User $user, string $name, AccountType $type, int $balance): Account
{
    $account = Account::factory()->create(['user_id' => $user->id, 'name' => $name, 'type' => $type, 'currency_code' => 'EUR']);
    AccountBalance::factory()->create(['account_id' => $account->id, 'balance_date' => '2026-11-20', 'balance' => $balance]);

    return $account;
}

/**
 * @return list<int>
 */
function storedAmounts(ForecastItem $item): array
{
    return $item->versions()->pluck('amount')->all();
}

it('works the page out with the line as changed from a month on, without storing it', function () {
    $this->actingAs($this->user)->from($this->from)
        ->postJson(route('forecast.simulation.items.store', $this->item), $this->fromJanuary)
        ->assertRedirect($this->from)
        ->assertSessionHasNoErrors();

    expect(storedAmounts($this->item))->toBe([-50000])
        ->and($this->item->overrides()->count())->toBe(0);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.fields', null)
        ->where('simulation.change.itemId', $this->item->id)
        ->where('simulation.change.name', 'Index funds contribution')
        ->where('simulation.change.before', 50000)
        ->where('simulation.change.fields.amount', 100000)
        ->where('simulation.change.fields.scope', 'from_here')
        ->where('simulation.change.definition.versions.0.amount', -50000)
        ->has('simulation.accounts', 2)
        ->where('simulation.accounts.0.id', $this->checking->id)
        ->where('simulation.accounts.0.months.2.month', '2027-01')
        ->where('simulation.accounts.0.months.2.before', 300000 - 2 * 50000)
        ->where('simulation.accounts.0.months.2.after', 300000 - 50000 - 100000)
        ->where('simulation.accounts.1.months.12.after', 5000000 + 50000 + 11 * 100000)
        ->where('simulation.baseline.2.close', 300000 - 2 * 50000)
        ->where('forecast.plan.transfers.0.id', $this->item->id)
        ->where('forecast.plan.transfers.0.simulated', true)
        ->where('forecast.plan.transfers.0.amounts.2027-01', -100000));
});

it('works the page out with one occurrence changed, without storing it', function () {
    $this->actingAs($this->user)
        ->post(route('forecast.simulation.items.store', $this->item), [...$this->fromJanuary, 'scope' => 'occurrence'])
        ->assertSessionHasNoErrors();

    expect($this->item->overrides()->count())->toBe(0);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.accounts.0.months.2.after', 300000 - 50000 - 100000)
        ->where('simulation.accounts.0.months.3.after', 300000 - 50000 - 100000 - 50000));
});

it('carries the line on as a simulated one when a new day would move what came before', function () {
    $this->actingAs($this->user)
        ->post(route('forecast.simulation.items.store', $this->item), ['scope' => 'from_here', 'occurrence_date' => '2027-01-01', 'day' => 15])
        ->assertSessionHasNoErrors();

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page
        ->where('forecast.plan.transfers', fn ($rows): bool => collect($rows)->pluck('id')->sort()->values()->all() === [ForecastItem::SIMULATED_ID, $this->item->id]
            && collect($rows)->every(fn ($row): bool => $row['simulated'])));

    expect(ForecastItem::query()->sole()->ends_on)->toBeNull();
});

it('saves the simulated change when the user keeps it', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.items.store', $this->item), $this->fromJanuary);

    $this->actingAs($this->user)->from($this->from)
        ->post(route('forecast.simulation.apply'))
        ->assertRedirect($this->from)
        ->assertSessionHasNoErrors();

    expect(storedAmounts($this->item))->toBe([-50000, -100000]);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page
        ->where('simulation', null)
        ->where('forecast.plan.transfers.0.simulated', false));
});

it('saves the change as the line sheet changed it, in place of the simulated one', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.items.store', $this->item), $this->fromJanuary);

    $this->actingAs($this->user)
        ->post(route('forecast.simulation.items.keep', $this->item), [...$this->fromJanuary, 'amount' => 150000])
        ->assertSessionHasNoErrors();

    expect(storedAmounts($this->item))->toBe([-50000, -150000]);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page->where('simulation', null));
});

it('discards the simulated change and leaves the line as it was', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.items.store', $this->item), $this->fromJanuary);

    $this->actingAs($this->user)->delete(route('forecast.simulation.destroy'));

    expect(storedAmounts($this->item))->toBe([-50000]);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page
        ->where('simulation', null)
        ->where('forecast.plan.transfers.0.simulated', false));
});

it('simulates one thing at a time: a change replaces a new line and the other way round', function () {
    $sofa = ['type' => 'expense', 'name' => 'Sofa', 'account_id' => $this->checking->id, 'amount' => 50000, 'date' => '2026-12-10', 'frequency' => 'once'];

    $this->actingAs($this->user)->post(route('forecast.simulation.store'), $sofa);
    $this->actingAs($this->user)->post(route('forecast.simulation.items.store', $this->item), $this->fromJanuary);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.fields', null)
        ->where('simulation.change.itemId', $this->item->id));

    $this->actingAs($this->user)->post(route('forecast.simulation.store'), $sofa);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.change', null)
        ->where('simulation.fields.name', 'Sofa')
        ->where('forecast.plan.transfers.0.simulated', false));
});

it('checks a simulated change as it checks the line sheet', function () {
    $this->actingAs($this->user)
        ->post(route('forecast.simulation.items.store', $this->item), [...$this->fromJanuary, 'occurrence_date' => '2027-01-02'])
        ->assertSessionHasErrors('occurrence_date');

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page->where('simulation', null));
});

it('ends the simulation when the line changed is no longer forecast', function (Closure $leave) {
    $this->actingAs($this->user)->post(route('forecast.simulation.items.store', $this->item), $this->fromJanuary);
    $leave($this);

    $this->actingAs($this->user)->get(route('forecast.index', ['account' => 'all']))->assertOk()
        ->assertInertia(fn (Assert $page) => $page->where('simulation', null));

    $this->actingAs($this->user)->post(route('forecast.simulation.apply'))->assertSessionHasNoErrors();

    expect(ForecastItem::withTrashed()->find($this->item->id)?->versions()->pluck('amount')->all() ?? [])->not->toContain(-100000);
})->with([
    'archived' => [fn ($test) => $test->item->forceFill(['archived_at' => now()])->save()],
    'deleted' => [fn ($test) => $test->item->delete()],
    'its account left the forecast' => [fn ($test) => ForecastAccountSetting::query()->updateOrCreate(['account_id' => $test->checking->id], ['included' => false])],
]);

it('keeps each space to its own simulation and each user to their own lines', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.items.store', $this->item), $this->fromJanuary);

    $other = Space::factory()->create(['owner_id' => $this->user->id]);
    $this->user->forceFill(['current_space_id' => $other->id])->save();

    $this->actingAs($this->user->fresh())->get(route('forecast.index'))->assertInertia(fn (Assert $page) => $page->where('simulation', null));

    $stranger = User::factory()->onboarded()->paywallSeen()->subscribed()->create();
    Feature::for($stranger)->activate(Forecast::class);

    $this->actingAs($stranger)->post(route('forecast.simulation.items.store', $this->item), $this->fromJanuary)->assertNotFound();
});

it('has no endpoint to simulate a change without the Forecast flag', function (string $route) {
    Feature::for($this->user)->deactivate(Forecast::class);

    $this->actingAs($this->user)->postJson(route($route, $this->item), $this->fromJanuary)->assertNotFound();
})->with(['forecast.simulation.items.store', 'forecast.simulation.items.keep']);

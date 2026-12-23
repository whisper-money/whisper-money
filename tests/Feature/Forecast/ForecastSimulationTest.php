<?php

use App\Enums\AccountType;
use App\Enums\ForecastFrequency;
use App\Features\Forecast;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\ForecastAccountSetting;
use App\Models\ForecastItem;
use App\Models\Space;
use App\Models\User;
use Illuminate\Testing\TestResponse;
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
        ->postJson(route('forecast.simulation.store'), $this->transfer)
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
    'keep as changed' => ['POST', 'forecast.simulation.keep'],
    'discard' => ['DELETE', 'forecast.simulation.destroy'],
]);

/**
 * Simulates the line and reads the page of all accounts.
 *
 * @param  array<string, mixed>  $line
 */
function simulatedPage(User $user, array $line, string $account = 'all'): TestResponse
{
    test()->actingAs($user)->post(route('forecast.simulation.store'), $line)->assertSessionHasNoErrors();

    return test()->actingAs($user)->get(route('forecast.index', ['account' => $account]));
}

it('says an expense worsens the situation by lowering the net worth', function () {
    $expense = ['type' => 'expense', 'name' => 'Sofa', 'account_id' => $this->checking->id, 'amount' => 50000, 'date' => '2026-12-10', 'frequency' => 'once'];

    simulatedPage($this->user, $expense)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.verdict.level', 'worsens')
        ->where('simulation.verdict.reason', 'netWorth')
        ->where('simulation.verdict.alert.effect', 'none')
        ->where('simulation.verdict.lowest.after', 300000 - 50000)
        ->where('simulation.verdict.lowest.before', 300000)
        ->where('simulation.verdict.netWorth.currencyCode', 'EUR')
        ->etc());

    $this->actingAs($this->user)->get($this->from)->assertInertia(function (Assert $page) {
        $netWorth = $page->toArray()['props']['simulation']['verdict']['netWorth'];

        expect($netWorth['after'] - $netWorth['before'])->toBe(-50000);
    });
});

it('says a line that takes an account under its minimum worsens the situation', function () {
    $expense = ['type' => 'expense', 'name' => 'Car', 'account_id' => $this->checking->id, 'amount' => 400000, 'date' => '2026-12-10', 'frequency' => 'once'];

    simulatedPage($this->user, $expense)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.verdict.level', 'worsens')
        ->where('simulation.verdict.reason', 'alert')
        ->where('simulation.verdict.alert.effect', 'creates')
        ->where('simulation.verdict.alert.accountId', $this->checking->id)
        ->where('simulation.verdict.alert.accountName', 'Payroll')
        ->where('simulation.verdict.alert.month', '2026-12')
        ->where('simulation.verdict.lowest.monthsBelowBefore', 0)
        ->where('simulation.verdict.lowest.monthsBelowAfter', 12));
});

it('says a line that lifts an account out of its warning improves the situation', function () {
    $this->actingAs($this->user)->post(route('forecast.items.store'), [
        'type' => 'expense', 'name' => 'Car', 'account_id' => $this->checking->id, 'amount' => 400000, 'date' => '2026-12-10', 'frequency' => 'once',
    ])->assertSessionHasNoErrors();
    $inflow = ['type' => 'transfer', 'account_id' => $this->fund->id, 'destination_account_id' => $this->checking->id, 'amount' => 200000, 'date' => '2026-12-01', 'frequency' => 'once'];

    simulatedPage($this->user, $inflow)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.verdict.level', 'improves')
        ->where('simulation.verdict.reason', 'alert')
        ->where('simulation.verdict.alert.effect', 'fixes')
        ->where('simulation.verdict.alert.accountId', $this->checking->id)
        ->where('simulation.verdict.alert.month', '2026-12'));
});

it('says a transfer between accounts that bring no growth is neutral and what to watch', function () {
    $savings = simulationAccount($this->user, 'Savings', AccountType::Savings, 100000);
    $transfer = ['type' => 'transfer', 'account_id' => $this->checking->id, 'destination_account_id' => $savings->id, 'amount' => 100000, 'date' => '2026-12-01', 'frequency' => 'once'];

    simulatedPage($this->user, $transfer)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.verdict.level', 'neutral')
        ->where('simulation.verdict.reason', 'lowest')
        ->where('simulation.verdict.alert.effect', 'none')
        ->where('simulation.verdict.lowest.accountId', $this->checking->id)
        ->where('simulation.verdict.lowest.after', 200000));
});

it('says a transfer into an account that grows improves the situation', function () {
    ForecastAccountSetting::factory()->create(['account_id' => $this->fund->id, 'annual_rate_bps' => 1200]);
    $transfer = [...$this->transfer, 'frequency' => 'once'];

    simulatedPage($this->user, $transfer)->assertInertia(function (Assert $page) {
        $verdict = $page->toArray()['props']['simulation']['verdict'];

        expect($verdict['level'])->toBe('improves')
            ->and($verdict['reason'])->toBe('growth')
            ->and($verdict['alert']['effect'])->toBe('none')
            ->and($verdict['netWorth']['after'] - $verdict['netWorth']['before'])->toBeGreaterThan(0);
    });
});

it('lets money moved into a fund projected from its balance trend earn the return the trend implies', function () {
    // Only balances on file, rising 1,000 € a month to 120,000 € at the end of Oct 2026: about 0.83 % a month.
    $trendFund = simulationAccount($this->user, 'Trend fund', AccountType::Investment, 12_000_000);
    foreach (range(1, 11) as $monthsBack) {
        AccountBalance::factory()->create([
            'account_id' => $trendFund->id,
            'balance_date' => now()->startOfMonth()->subMonthsNoOverflow($monthsBack + 1)->endOfMonth()->toDateString(),
            'balance' => 12_000_000 - 100_000 * $monthsBack,
        ]);
    }
    $transfer = [...$this->transfer, 'destination_account_id' => $trendFund->id, 'amount' => 20000];

    simulatedPage($this->user, $transfer)->assertInertia(function (Assert $page) use ($trendFund) {
        $simulation = $page->toArray()['props']['simulation'];
        $fund = collect($simulation['accounts'])->firstWhere('id', $trendFund->id);
        $last = end($fund['months']);
        $moved = 20000 * 12;

        expect($simulation['verdict']['level'])->toBe('improves')
            ->and($simulation['verdict']['reason'])->toBe('growth')
            ->and($last['after'] - $last['before'])->toBeGreaterThan($moved);
    });
});

it('says a transfer that takes the account it leaves under its minimum worsens the situation, whatever the growth', function () {
    ForecastAccountSetting::factory()->create(['account_id' => $this->fund->id, 'annual_rate_bps' => 1200]);

    simulatedPage($this->user, $this->transfer)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.verdict.level', 'worsens')
        ->where('simulation.verdict.alert.effect', 'creates')
        ->where('simulation.verdict.alert.accountId', $this->checking->id)
        ->where('simulation.verdict.alert.month', '2027-03'));
});

it('draws the view without the simulation only when the simulation moves it', function () {
    $savings = simulationAccount($this->user, 'Savings', AccountType::Savings, 100000);

    simulatedPage($this->user, $this->transfer, $this->checking->id)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.baseline.12.close', 300000)
        ->where('simulation.baseline.12.month', '2027-11'));

    $this->actingAs($this->user)->get(route('forecast.index', ['account' => $savings->id]))
        ->assertInertia(fn (Assert $page) => $page->where('simulation.baseline', null)->has('simulation.verdict'));

    $this->actingAs($this->user)->get($this->from)
        ->assertInertia(fn (Assert $page) => $page->where('simulation.baseline.12.close', 300000 + 5000000 + 100000));
});

it('keeps the line as the add sheet changed it, in place of the simulated one', function () {
    $this->actingAs($this->user)->post(route('forecast.simulation.store'), $this->transfer);

    $this->actingAs($this->user)->from($this->from)
        ->post(route('forecast.simulation.keep'), [...$this->transfer, 'amount' => 50000, 'frequency' => 'once'])
        ->assertRedirect($this->from)
        ->assertSessionHasNoErrors();

    $item = ForecastItem::query()->sole();

    expect($item->frequency)->toBe(ForecastFrequency::Once)
        ->and($item->versions()->sole()->amount)->toBe(-50000);

    $this->actingAs($this->user)->get($this->from)->assertInertia(fn (Assert $page) => $page->where('simulation', null));
});

it('says a line that eases a warning without fixing it improves the situation', function () {
    $this->actingAs($this->user)->post(route('forecast.items.store'), [
        'type' => 'expense', 'name' => 'Car', 'account_id' => $this->checking->id, 'amount' => 400000, 'date' => '2026-12-10', 'frequency' => 'once',
    ])->assertSessionHasNoErrors();
    $inflow = ['type' => 'transfer', 'account_id' => $this->fund->id, 'destination_account_id' => $this->checking->id, 'amount' => 50000, 'date' => '2026-12-01', 'frequency' => 'once'];

    simulatedPage($this->user, $inflow)->assertInertia(fn (Assert $page) => $page
        ->where('simulation.verdict.level', 'improves')
        ->where('simulation.verdict.reason', 'alert')
        ->where('simulation.verdict.alert.effect', 'eases')
        ->where('simulation.verdict.alert.accountId', $this->checking->id));
});

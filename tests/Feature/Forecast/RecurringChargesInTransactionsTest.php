<?php

use App\Enums\ForecastSuggestionKind;
use App\Features\Forecast;
use App\Features\RecurringChargesInTransactions;
use App\Models\ForecastDismissal;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Forecast\RecurringCharges;
use Inertia\Testing\AssertableInertia;
use Laravel\Pennant\Feature;

/**
 * The "Recurring charges" panel on the Transactions page, on 26 Nov 2026,
 * over the history recurringChargesHistory() books: Mapfre (quarterly),
 * Basic Fit and Netflix (monthly).
 */
beforeEach(function () {
    $this->travelTo('2026-11-26 12:00:00');

    $this->user = User::factory()->onboarded()->paywallSeen()->subscribed()->create(['currency_code' => 'EUR']);
    [$this->checking, $this->leisure] = recurringChargesHistory($this->user);
});

function activateRecurringInTransactions(User $user): void
{
    Feature::for($user)->activate([Forecast::class, RecurringChargesInTransactions::class]);
}

it('leaves the Transactions page alone with the flag off', function (bool $forecast) {
    if ($forecast) {
        Feature::for($this->user)->activate(Forecast::class);
    }

    $response = $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->missing('recurringCharges')
            ->where('features.recurringInTransactions', false));

    expect(data_get($response->viewData('page'), 'deferredProps.recurring-charges'))->toBeNull();
})->with(['forecast off' => false, 'forecast on' => true]);

it('needs the forecast too, since its charges and their keep/drop endpoints belong to it', function () {
    Feature::for($this->user)->activate(RecurringChargesInTransactions::class);

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->missing('recurringCharges')
            ->where('features.recurringInTransactions', false));
});

it('sends the recurring charges after the rows, with their transactions, next charge, kind and totals', function () {
    activateRecurringInTransactions($this->user);
    $netflixIds = Transaction::query()->where('description', 'NETFLIX.COM')->orderBy('transaction_date')->pluck('id')->all();

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->where('features.recurringInTransactions', true)
            ->missing('recurringCharges')
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->has('recurringCharges.charges', 3)
                ->where('recurringCharges.charges.0.name', 'Mapfre')
                ->where('recurringCharges.charges.0.nextChargeOn', '2027-02-12')
                ->where('recurringCharges.charges.2.name', 'Netflix')
                ->where('recurringCharges.charges.2.transactionIds', $netflixIds)
                ->where('recurringCharges.charges.2.lastChargedOn', '2026-11-05')
                ->where('recurringCharges.charges.2.nextChargeOn', '2026-12-05')
                ->where('recurringCharges.charges.2.kind', 'subscription')
                ->where('recurringCharges.totals', [['currencyCode' => 'EUR', 'monthly' => 16099, 'yearly' => 193188]])
                ->where('recurringCharges.unreviewedCount', 3)));
});

it('sends the charges once per visit, not again when the filters change', function () {
    activateRecurringInTransactions($this->user);

    $page = $this->actingAs($this->user)->get(route('transactions.index'))->viewData('page');

    expect($page['deferredProps']['recurring-charges'])->toBe(['recurringCharges'])
        ->and($page['onceProps'])->toHaveKey('recurringCharges');
});

it('counts as unreviewed only the charges neither kept nor dropped', function () {
    activateRecurringInTransactions($this->user);
    $charges = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id);
    ForecastDismissal::factory()->create(['user_id' => $this->user->id, 'fingerprint' => $charges[1]->key, 'kind' => ForecastSuggestionKind::Kept]);
    $this->actingAs($this->user)->post(route('forecast.recurring-charges.drops.store'), ['key' => $charges[2]->key])->assertRedirect();

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.1.kept', true)
                ->where('recurringCharges.charges.2.drop.reduction', 1599)
                ->where('recurringCharges.unreviewedCount', 1)));
});

it('calls a charge outside the expense categories fixed, following canDrop', function () {
    activateRecurringInTransactions($this->user);
    $refunds = forecastIncomeCategory($this->user, name: 'Refunds');
    foreach (['2026-07', '2026-08', '2026-09', '2026-10', '2026-11'] as $month) {
        forecastCharge($this->checking, "{$month}-20", -10000, 'DEVOLUCION', $refunds, ['creditor_name' => 'Pension Fund']);
    }

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.0.name', 'Mapfre')
                ->where('recurringCharges.charges.0.canDrop', true)
                ->where('recurringCharges.charges.0.kind', 'subscription')
                ->where('recurringCharges.charges.1.name', 'Pension Fund')
                ->where('recurringCharges.charges.1.canDrop', false)
                ->where('recurringCharges.charges.1.kind', 'fixed')));
});

it('shares the flag as off with guests', function () {
    Feature::for(null)->activate([Forecast::class, RecurringChargesInTransactions::class]);

    $this->withoutVite()->get(route('home'))
        ->assertInertia(fn (AssertableInertia $page) => $page->where('features.recurringInTransactions', false));
});

<?php

use App\Enums\ForecastSuggestionKind;
use App\Features\Forecast;
use App\Models\Account;
use App\Models\ForecastDismissal;
use App\Models\ForecastEstimateAdjustment;
use App\Models\ForecastRecurringDrop;
use App\Models\User;
use App\Services\Forecast\Data\CategoryEstimate;
use App\Services\Forecast\Data\RecurringCharge;
use App\Services\Forecast\ForecastPlanBuilder;
use App\Services\Forecast\ForecastStartOver;
use App\Services\Forecast\RecurringCharges;
use Inertia\Testing\AssertableInertia;
use Laravel\Pennant\Feature;

/**
 * The recurring charges on 26 Nov 2026: a checking account paying a gym
 * (45.00) and Netflix (14.99, then 15.99) every month in "Leisure", a home
 * insurance (300.00) every quarter, and transferring 500 to savings every
 * month; it is also paid a salary. The Forecast page no longer lists them,
 * and keep / drop are gone, but the drops users made before stay.
 */
beforeEach(function () {
    $this->travelTo('2026-11-26 12:00:00');
    config(['subscriptions.enabled' => true]);

    $this->user = User::factory()->onboarded()->paywallSeen()->subscribed()->create(['currency_code' => 'EUR']);
    Feature::for($this->user)->activate(Forecast::class);
    [$this->checking, $this->leisure] = recurringChargesHistory($this->user);
});

function recurringChargeNamed(User $user, string $name): RecurringCharge
{
    return collect(app(RecurringCharges::class)->for($user, $user->current_space_id))->firstOrFail(fn (RecurringCharge $charge): bool => $charge->name === $name);
}

function leisurePlanned(User $user, Account $account, string $categoryId, string $month): ?int
{
    $estimate = collect(app(ForecastPlanBuilder::class)->build($user, $user->current_space_id, [$account->id], 3)->categoryEstimates)
        ->first(fn (CategoryEstimate $estimate): bool => $estimate->categoryId === $categoryId && $estimate->month === $month && ! $estimate->isIncome());

    return $estimate?->planned;
}

/**
 * What "I'm dropping it" left behind on Netflix before it went: next month's
 * Leisure estimate lowered by the charge, and the drop that did it.
 */
function pastNetflixDrop(User $user, Account $checking, string $leisureId): ForecastRecurringDrop
{
    $adjustment = ForecastEstimateAdjustment::factory()->create([
        'user_id' => $user->id, 'account_id' => $checking->id, 'category_id' => $leisureId,
        'starts_on' => '2026-12-01', 'ends_on' => null, 'amount' => 4400,
    ]);

    return ForecastRecurringDrop::factory()->create([
        'user_id' => $user->id,
        'forecast_estimate_adjustment_id' => $adjustment->id,
        'charge_key' => recurringChargeNamed($user, 'Netflix')->key,
        'reduction' => 1599,
        'adjustment_amount' => 4400,
    ]);
}

it('lists the outgoing charges only, the most expensive a month first, at the median of their last three charges', function () {
    $charges = app(RecurringCharges::class)->for($this->user, $this->user->current_space_id);

    expect(array_map(fn (RecurringCharge $charge): array => [$charge->name, $charge->frequency->value, $charge->amount, $charge->monthly, $charge->yearly], $charges))->toBe([
        ['Mapfre', 'quarterly', 30000, 10000, 120000],
        ['Basic Fit', 'monthly', 4500, 4500, 54000],
        ['Netflix', 'monthly', 1599, 1599, 19188],
    ])
        ->and($charges[2]->categoryId)->toBe($this->leisure->id)
        ->and($charges[2]->lastChargedOn)->toBe('2026-11-05');
});

it('lists semiannual charges and yearly ones paid only twice, the first more than 18 months ago', function () {
    forecastCharge($this->checking, '2025-03-14', -8900, 'LINEA DIRECTA SEGURO COCHE', attributes: ['creditor_name' => 'Linea Directa']);
    forecastCharge($this->checking, '2026-03-16', -9400, 'LINEA DIRECTA SEGURO COCHE', attributes: ['creditor_name' => 'Linea Directa']);
    foreach (['2025-06-20', '2025-12-19', '2026-06-22'] as $date) {
        forecastCharge($this->checking, $date, -24000, 'IBI AYUNTAMIENTO', attributes: ['creditor_name' => 'Ayuntamiento']);
    }

    $charges = collect(app(RecurringCharges::class)->for($this->user, $this->user->current_space_id))->keyBy('name');

    expect($charges->get('Linea Directa'))
        ->frequency->value->toBe('yearly')
        ->yearly->toBe(9150)
        ->nextChargeOn->toBe('2027-03-15')
        ->and($charges->get('Ayuntamiento'))
        ->frequency->value->toBe('semiannual')
        ->monthly->toBe(4000)
        ->nextChargeOn->toBe('2026-12-20');
});

it('no longer sends recurring charges with the Forecast page', function () {
    $response = $this->actingAs($this->user)->get(route('forecast.index', ['account' => $this->checking->id]))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page->missing('recurringCharges'));

    expect(data_get($response->viewData('page'), 'deferredProps.recurring-charges'))->toBeNull();
});

it('has no keep or drop endpoints any more', function () {
    $key = ['key' => recurringChargeNamed($this->user, 'Netflix')->key];
    $drop = pastNetflixDrop($this->user, $this->checking, $this->leisure->id);

    $this->actingAs($this->user)->post('/forecast/recurring-charges/drops', $key)->assertNotFound();
    $this->actingAs($this->user)->delete("/forecast/recurring-charges/drops/{$drop->id}")->assertNotFound();
    $this->actingAs($this->user)->post('/forecast/recurring-charges/keeps', $key)->assertNotFound();
    $this->actingAs($this->user)->delete('/forecast/recurring-charges/keeps', $key)->assertNotFound();

    expect(ForecastRecurringDrop::query()->count())->toBe(1)
        ->and(ForecastDismissal::query()->count())->toBe(0);
});

it('keeps lowering the forecast by what a past drop took off', function () {
    pastNetflixDrop($this->user, $this->checking, $this->leisure->id);

    expect(leisurePlanned($this->user, $this->checking, $this->leisure->id, '2026-11'))->toBe(5999)
        ->and(leisurePlanned($this->user, $this->checking, $this->leisure->id, '2026-12'))->toBe(4400)
        ->and(leisurePlanned($this->user, $this->checking, $this->leisure->id, '2027-01'))->toBe(4400);
});

it('clears past drops and kept charges when the user starts over', function () {
    pastNetflixDrop($this->user, $this->checking, $this->leisure->id);
    ForecastDismissal::factory()->create(['user_id' => $this->user->id, 'fingerprint' => recurringChargeNamed($this->user, 'Basic Fit')->key, 'kind' => ForecastSuggestionKind::Kept]);

    app(ForecastStartOver::class)->startOver($this->user, $this->user->current_space_id);

    expect(ForecastRecurringDrop::query()->count())->toBe(0)
        ->and(ForecastDismissal::query()->count())->toBe(0);
});

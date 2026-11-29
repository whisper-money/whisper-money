<?php

use App\Enums\ForecastSuggestionKind;
use App\Enums\RecurringChargeKind;
use App\Enums\RecurringChargeKindSource;
use App\Features\Forecast;
use App\Features\RecurringChargesInTransactions;
use App\Jobs\ClassifyRecurringChargesJob;
use App\Models\ForecastDismissal;
use App\Models\ForecastRecurringDrop;
use App\Models\ForecastRecurringKind;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Forecast\RecurringCharges;
use Illuminate\Support\Facades\Queue;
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

/**
 * The panel's flag alone: it does not need the Forecast flag.
 */
function activateRecurringInTransactions(User $user): void
{
    Feature::for($user)->activate(RecurringChargesInTransactions::class);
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

it('shows the panel with or without the forecast', function (bool $forecast) {
    activateRecurringInTransactions($this->user);

    if ($forecast) {
        Feature::for($this->user)->activate(Forecast::class);
    }

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->where('features.recurringInTransactions', true)
            ->where('features.forecast', $forecast)
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->has('recurringCharges.charges', 3)));
})->with(['forecast off' => false, 'forecast on' => true]);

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
                ->where('recurringCharges.charges.2.kind', null)
                ->where('recurringCharges.charges.2.kindSource', null)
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

it('leaves every charge unclassified until the user or the AI classifies it', function () {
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
                ->where('recurringCharges.charges.0.kind', null)
                ->where('recurringCharges.charges.1.name', 'Pension Fund')
                ->where('recurringCharges.charges.1.canDrop', false)
                ->where('recurringCharges.charges.1.kind', null)));
});

it('sends the unclassified charges of a Pro user with AI consent to the AI, and no one else\'s', function (bool $consent, bool $dispatched) {
    Queue::fake();
    activateRecurringInTransactions($this->user);

    if ($consent) {
        $this->user->recordAiConsent();
    }

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload->has('recurringCharges.charges', 3)));

    Queue::assertPushedTimes(ClassifyRecurringChargesJob::class, $dispatched ? 1 : 0);
})->with([
    'with consent' => [true, true],
    'without consent' => [false, false],
]);

it('does not send the AI charges someone already classified', function () {
    Queue::fake();
    activateRecurringInTransactions($this->user);
    $this->user->recordAiConsent();
    foreach (app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id) as $charge) {
        ForecastRecurringKind::query()->create(['user_id' => $this->user->id, 'charge_key' => $charge->key, 'kind' => null, 'source' => RecurringChargeKindSource::Ai]);
    }

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload->where('recurringCharges.charges.0.kindSource', 'ai')));

    Queue::assertNotPushed(ClassifyRecurringChargesJob::class);
});

it('lets the user move a charge to fixed and back, overriding the kind worked out for it', function () {
    activateRecurringInTransactions($this->user);
    $netflix = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[2];
    $this->actingAs($this->user)->from(route('transactions.index'))
        ->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => 'fixed'])
        ->assertRedirect(route('transactions.index'));

    expect(ForecastRecurringKind::query()->sole())
        ->charge_key->toBe($netflix->key)
        ->kind->toBe(RecurringChargeKind::Fixed)
        ->source->toBe(RecurringChargeKindSource::User)
        ->space_id->toBe($this->user->activeSpace()->id);

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.2.kind', 'fixed')
                ->where('recurringCharges.charges.2.kindSource', 'user')
                ->where('recurringCharges.charges.2.canDrop', true)
                ->where('recurringCharges.charges.1.kind', null)));

    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => 'subscription'])->assertRedirect();

    expect(ForecastRecurringKind::query()->sole()->kind)->toBe(RecurringChargeKind::Subscription);
});

it('moves a charge outside the expense categories to subscriptions', function () {
    activateRecurringInTransactions($this->user);
    $refunds = forecastIncomeCategory($this->user, name: 'Refunds');
    foreach (['2026-07', '2026-08', '2026-09', '2026-10', '2026-11'] as $month) {
        forecastCharge($this->checking, "{$month}-20", -10000, 'DEVOLUCION', $refunds, ['creditor_name' => 'Pension Fund']);
    }
    $pension = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[1];

    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), ['key' => $pension->key, 'kind' => 'subscription'])->assertRedirect();

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.1.name', 'Pension Fund')
                ->where('recurringCharges.charges.1.kind', 'subscription')
                ->where('recurringCharges.charges.1.canDrop', false)));
});

it('refuses a kind it does not know, and a charge the user does not pay', function (array $payload, int $status) {
    activateRecurringInTransactions($this->user);
    $netflix = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[2];

    $this->actingAs($this->user)
        ->putJson(route('forecast.recurring-charges.kinds.update'), [...['key' => $netflix->key, 'kind' => 'fixed'], ...$payload])
        ->assertStatus($status);

    expect(ForecastRecurringKind::query()->count())->toBe(0);
})->with([
    'unknown kind' => [['kind' => 'loan'], 422],
    'unknown charge' => [['key' => str_repeat('a', 40)], 404],
]);

it('keeps one user\'s kinds away from another\'s', function () {
    activateRecurringInTransactions($this->user);
    $netflix = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[2];
    $other = User::factory()->onboarded()->paywallSeen()->subscribed()->create(['currency_code' => 'EUR']);
    activateRecurringInTransactions($other);
    recurringChargesHistory($other);

    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => 'fixed'])->assertRedirect();

    $this->actingAs($other)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.2.name', 'Netflix')
                ->where('recurringCharges.charges.2.kind', null)));
});

it('opens keep, drop and kind to a user with either flag', function (string $flag) {
    Feature::for($this->user)->activate($flag);
    $charges = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id);
    [$mapfre, $netflix] = [$charges[0], $charges[2]];

    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => 'fixed'])->assertRedirect();
    $this->actingAs($this->user)->post(route('forecast.recurring-charges.keeps.store'), ['key' => $mapfre->key])->assertRedirect();
    $this->actingAs($this->user)->delete(route('forecast.recurring-charges.keeps.destroy'), ['key' => $mapfre->key])->assertRedirect();
    $this->actingAs($this->user)->post(route('forecast.recurring-charges.drops.store'), ['key' => $mapfre->key])->assertRedirect();
    $drop = ForecastRecurringDrop::query()->where('user_id', $this->user->id)->sole();
    $this->actingAs($this->user)->delete(route('forecast.recurring-charges.drops.destroy', $drop))->assertRedirect();

    expect(ForecastRecurringKind::query()->where('user_id', $this->user->id)->sole()->kind)->toBe(RecurringChargeKind::Fixed)
        ->and(ForecastDismissal::query()->where('user_id', $this->user->id)->exists())->toBeFalse()
        ->and(ForecastRecurringDrop::query()->where('user_id', $this->user->id)->exists())->toBeFalse();
})->with(['recurring charges in transactions' => RecurringChargesInTransactions::class, 'forecast' => Forecast::class]);

it('hides keep, drop and kind from a user with neither flag', function () {
    $charges = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id);
    $key = ['key' => $charges[2]->key];
    $drop = ForecastRecurringDrop::factory()->create(['user_id' => $this->user->id, 'charge_key' => $charges[2]->key]);

    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), [...$key, 'kind' => 'fixed'])->assertNotFound();
    $this->actingAs($this->user)->post(route('forecast.recurring-charges.keeps.store'), $key)->assertNotFound();
    $this->actingAs($this->user)->delete(route('forecast.recurring-charges.keeps.destroy'), $key)->assertNotFound();
    $this->actingAs($this->user)->post(route('forecast.recurring-charges.drops.store'), $key)->assertNotFound();
    $this->actingAs($this->user)->delete(route('forecast.recurring-charges.drops.destroy', $drop))->assertNotFound();
    $this->actingAs($this->user)->get(route('forecast.index'))->assertNotFound();

    expect(ForecastRecurringKind::query()->exists())->toBeFalse();
});

it('shares the flag as off with guests', function () {
    Feature::for(null)->activate([Forecast::class, RecurringChargesInTransactions::class]);

    $this->withoutVite()->get(route('home'))
        ->assertInertia(fn (AssertableInertia $page) => $page->where('features.recurringInTransactions', false));
});

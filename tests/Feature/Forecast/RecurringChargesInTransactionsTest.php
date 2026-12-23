<?php

use App\Enums\RecurringChargeKind;
use App\Enums\RecurringChargeKindSource;
use App\Features\Forecast;
use App\Jobs\ClassifyRecurringChargesJob;
use App\Models\ForecastRecurringKind;
use App\Models\ForecastRecurringView;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Forecast\Data\RecurringCharge;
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
 * The user opened the panel with `$charges` in it.
 *
 * @param  list<RecurringCharge>  $charges
 */
function markRecurringChargesSeen(User $user, array $charges): void
{
    foreach ($charges as $charge) {
        ForecastRecurringView::factory()->create(['user_id' => $user->id, 'charge_key' => $charge->key]);
    }
}

it('shows the panel to every user, with or without the forecast', function (bool $forecast) {
    if ($forecast) {
        Feature::for($this->user)->activate(Forecast::class);
    }

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->where('features.forecast', $forecast)
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->has('recurringCharges.charges', 3)));
})->with(['forecast off' => false, 'forecast on' => true]);

it('sends the recurring charges after the rows, with their transactions, next charge, kind and totals', function () {
    $netflixIds = Transaction::query()->where('description', 'NETFLIX.COM')->orderBy('transaction_date')->pluck('id')->all();

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page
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

    $page = $this->actingAs($this->user)->get(route('transactions.index'))->viewData('page');

    expect($page['deferredProps']['recurring-charges'])->toBe(['recurringCharges'])
        ->and($page['onceProps'])->toHaveKey('recurringCharges');
});

it('counts as unreviewed only the seen charges nobody classified yet', function () {
    $charges = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id);
    markRecurringChargesSeen($this->user, $charges);
    ForecastRecurringKind::query()->create(['user_id' => $this->user->id, 'charge_key' => $charges[0]->key, 'kind' => RecurringChargeKind::Fixed, 'source' => RecurringChargeKindSource::User]);
    ForecastRecurringKind::query()->create(['user_id' => $this->user->id, 'charge_key' => $charges[1]->key, 'kind' => null, 'source' => RecurringChargeKindSource::Ai]);

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->missing('recurringCharges.charges.0.kept')
                ->missing('recurringCharges.charges.0.drop')
                ->missing('recurringCharges.charges.0.canDrop')
                ->where('recurringCharges.unreviewedCount', 2)));
});

it('leaves every charge unclassified until the user or the AI classifies it', function () {
    $refunds = forecastIncomeCategory($this->user, name: 'Refunds');
    foreach (['2026-07', '2026-08', '2026-09', '2026-10', '2026-11'] as $month) {
        forecastCharge($this->checking, "{$month}-20", -10000, 'DEVOLUCION', $refunds, ['creditor_name' => 'Pension Fund']);
    }

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.0.name', 'Mapfre')
                ->where('recurringCharges.charges.0.kind', null)
                ->where('recurringCharges.charges.1.name', 'Pension Fund')
                ->where('recurringCharges.charges.1.kind', null)));
});

it('sends the unclassified charges of a Pro user with AI consent to the AI, and no one else\'s', function (bool $consent, bool $dispatched) {
    Queue::fake();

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
    $this->user->recordAiConsent();
    foreach (app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id) as $charge) {
        ForecastRecurringKind::query()->create(['user_id' => $this->user->id, 'charge_key' => $charge->key, 'kind' => null, 'source' => RecurringChargeKindSource::Ai]);
    }

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload->where('recurringCharges.charges.0.kindSource', 'ai')));

    Queue::assertNotPushed(ClassifyRecurringChargesJob::class);
});

it('lets the user move a charge to fixed and back, overriding the kind worked out for it', function () {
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
                ->where('recurringCharges.charges.1.kind', null)));

    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => 'subscription'])->assertRedirect();

    expect(ForecastRecurringKind::query()->sole()->kind)->toBe(RecurringChargeKind::Subscription);
});

it('takes a charge the user says is not recurring out of the list, the totals, the count and the marks, and lists it apart', function () {
    $netflix = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[2];

    $this->actingAs($this->user)->from(route('transactions.index'))
        ->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => 'not_recurring'])
        ->assertRedirect(route('transactions.index'));

    expect(ForecastRecurringKind::query()->sole())
        ->kind->toBe(RecurringChargeKind::NotRecurring)
        ->source->toBe(RecurringChargeKindSource::User);

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->has('recurringCharges.charges', 2)
                ->where('recurringCharges.charges', fn ($charges): bool => collect($charges)->doesntContain('key', $netflix->key))
                ->where('recurringCharges.totals', [['currencyCode' => 'EUR', 'monthly' => 16099 - 1599, 'yearly' => 193188 - 19188]])
                ->where('recurringCharges.unreviewedCount', 2)
                ->where('recurringCharges.dismissed', [[
                    'key' => $netflix->key,
                    'name' => 'Netflix',
                    'accountName' => $this->checking->name,
                    'currencyCode' => 'EUR',
                    'frequency' => 'monthly',
                    'amount' => 1599,
                ]])));
});

it('restores a dismissed charge as unclassified, without sending it to the AI again', function () {
    Queue::fake();
    $this->user->recordAiConsent();
    $charges = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id);
    foreach ($charges as $charge) {
        ForecastRecurringKind::query()->create(['user_id' => $this->user->id, 'charge_key' => $charge->key, 'kind' => RecurringChargeKind::Fixed, 'source' => RecurringChargeKindSource::Ai]);
    }
    $netflix = $charges[2];

    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => 'not_recurring'])->assertRedirect();
    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => null])->assertRedirect();

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->has('recurringCharges.charges', 3)
                ->where('recurringCharges.charges.2.kind', null)
                ->where('recurringCharges.charges.2.kindSource', 'user')
                ->where('recurringCharges.dismissed', [])));

    Queue::assertNotPushed(ClassifyRecurringChargesJob::class);
});

it('moves a charge outside the expense categories to subscriptions', function () {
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
                ->where('recurringCharges.charges.1.kind', 'subscription')));
});

it('refuses a kind it does not know, and a charge the user does not pay', function (array $payload, int $status) {
    $netflix = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[2];

    $this->actingAs($this->user)
        ->putJson(route('forecast.recurring-charges.kinds.update'), [...['key' => $netflix->key, 'kind' => 'fixed'], ...$payload])
        ->assertStatus($status);

    expect(ForecastRecurringKind::query()->count())->toBe(0);
})->with([
    'unknown kind' => [['kind' => 'loan'], 422],
    'unknown charge' => [['key' => str_repeat('a', 40)], 404],
]);

it('refuses a classification without a kind', function () {
    $netflix = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[2];

    $this->actingAs($this->user)
        ->putJson(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key])
        ->assertJsonValidationErrors('kind');
});

it('keeps one user\'s kinds away from another\'s', function () {
    $netflix = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[2];
    $other = User::factory()->onboarded()->paywallSeen()->subscribed()->create(['currency_code' => 'EUR']);
    recurringChargesHistory($other);

    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => 'fixed'])->assertRedirect();

    $this->actingAs($other)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.2.name', 'Netflix')
                ->where('recurringCharges.charges.2.kind', null)));
});

it('lets every user move a charge to a kind, Forecast or not', function (bool $forecast) {
    if ($forecast) {
        Feature::for($this->user)->activate(Forecast::class);
    }
    $netflix = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[2];

    $this->actingAs($this->user)->put(route('forecast.recurring-charges.kinds.update'), ['key' => $netflix->key, 'kind' => 'fixed'])->assertRedirect();

    expect(ForecastRecurringKind::query()->where('user_id', $this->user->id)->sole()->kind)->toBe(RecurringChargeKind::Fixed);
})->with(['forecast off' => false, 'forecast on' => true]);

it('shows every charge as new to a user who never opened the panel, and counts each charge once', function () {
    $charges = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id);
    ForecastRecurringKind::query()->create(['user_id' => $this->user->id, 'charge_key' => $charges[0]->key, 'kind' => RecurringChargeKind::Fixed, 'source' => RecurringChargeKindSource::User]);

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.0.isNew', true)
                ->where('recurringCharges.charges.1.isNew', true)
                ->where('recurringCharges.charges.2.isNew', true)
                ->where('recurringCharges.unreviewedCount', 3)));
});

it('counts a classified charge while it is new, and stops once it is seen', function () {
    $charges = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id);
    foreach ($charges as $charge) {
        ForecastRecurringKind::query()->create(['user_id' => $this->user->id, 'charge_key' => $charge->key, 'kind' => RecurringChargeKind::Fixed, 'source' => RecurringChargeKindSource::User]);
    }
    markRecurringChargesSeen($this->user, [$charges[0], $charges[1]]);

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.0.isNew', false)
                ->where('recurringCharges.charges.2.isNew', true)
                ->where('recurringCharges.unreviewedCount', 1)));
});

it('marks the charges the panel showed as seen, in the user\'s space, once each', function () {
    $keys = array_map(fn (RecurringCharge $charge): string => $charge->key, app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id));

    $this->actingAs($this->user)->from(route('transactions.index'))
        ->post(route('forecast.recurring-charges.views.store'), ['keys' => $keys])
        ->assertRedirect(route('transactions.index'));
    $firstSeenAt = ForecastRecurringView::query()->where('charge_key', $keys[0])->sole()->seen_at;

    $this->travel(1)->day();
    $this->actingAs($this->user)->post(route('forecast.recurring-charges.views.store'), ['keys' => $keys])->assertRedirect();

    expect(ForecastRecurringView::query()->count())->toBe(3)
        ->and(ForecastRecurringView::query()->where('space_id', $this->user->activeSpace()->id)->count())->toBe(3)
        ->and(ForecastRecurringView::query()->where('charge_key', $keys[0])->sole()->seen_at->equalTo($firstSeenAt))->toBeTrue();

    $this->actingAs($this->user)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.0.isNew', false)
                ->where('recurringCharges.unreviewedCount', 3)));
});

it('keeps one user\'s seen charges away from another\'s', function () {
    $charges = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id);
    $other = User::factory()->onboarded()->paywallSeen()->subscribed()->create(['currency_code' => 'EUR']);
    recurringChargesHistory($other);

    $this->actingAs($this->user)->post(route('forecast.recurring-charges.views.store'), ['keys' => array_map(fn (RecurringCharge $charge): string => $charge->key, $charges)])->assertRedirect();

    $this->actingAs($other)->get(route('transactions.index'))
        ->assertInertia(fn (AssertableInertia $page) => $page
            ->loadDeferredProps('recurring-charges', fn (AssertableInertia $reload) => $reload
                ->where('recurringCharges.charges.0.isNew', true)));
});

it('refuses seen keys that are not charge keys', function (array $payload) {

    $this->actingAs($this->user)->postJson(route('forecast.recurring-charges.views.store'), $payload)->assertUnprocessable();

    expect(ForecastRecurringView::query()->exists())->toBeFalse();
})->with([
    'no keys' => [['keys' => []]],
    'not a list' => [['keys' => 'abc']],
    'wrong size' => [['keys' => ['abc']]],
    'repeated' => [['keys' => [str_repeat('a', 40), str_repeat('a', 40)]]],
    'too many' => [['keys' => array_map(fn (int $i): string => sha1((string) $i), range(1, 501))]],
]);

it('asks a guest to log in before classifying a charge or marking charges seen', function () {
    $this->put(route('forecast.recurring-charges.kinds.update'), ['key' => str_repeat('a', 40), 'kind' => 'fixed'])->assertRedirect();
    $this->post(route('forecast.recurring-charges.views.store'), ['keys' => [str_repeat('a', 40)]])->assertRedirect();

    expect(ForecastRecurringKind::query()->exists())->toBeFalse()
        ->and(ForecastRecurringView::query()->exists())->toBeFalse();
});

it('keeps the demo account from classifying or marking seen the charges everybody shares', function () {
    config(['app.demo.email' => 'demo@whisper.money']);
    $this->user->forceFill(['email' => 'demo@whisper.money'])->save();
    $key = app(RecurringCharges::class)->for($this->user, $this->user->activeSpace()->id)[2]->key;

    $this->actingAs($this->user)->putJson(route('forecast.recurring-charges.kinds.update'), ['key' => $key, 'kind' => 'fixed'])->assertForbidden();
    $this->actingAs($this->user)->postJson(route('forecast.recurring-charges.views.store'), ['keys' => [$key]])->assertForbidden();

    expect(ForecastRecurringKind::query()->exists())->toBeFalse()
        ->and(ForecastRecurringView::query()->exists())->toBeFalse();
});

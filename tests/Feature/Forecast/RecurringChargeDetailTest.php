<?php

use App\Features\RecurringChargesInTransactions;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Forecast\Data\RecurringCharge;
use App\Services\Forecast\RecurringChargeHistory;
use App\Services\Forecast\RecurringCharges;
use Laravel\Pennant\Feature;

/**
 * One charge opened from the Transactions page's "Recurring charges" panel,
 * on 26 Nov 2026, over the history recurringChargesHistory() books: Netflix
 * from May 2026 (14.99, then 15.99 from October) and Mapfre every quarter.
 */
beforeEach(function () {
    $this->travelTo('2026-11-26 12:00:00');

    $this->user = User::factory()->onboarded()->paywallSeen()->subscribed()->create(['currency_code' => 'EUR']);
    recurringChargesHistory($this->user);
    Feature::for($this->user)->activate(RecurringChargesInTransactions::class);
});

function detailChargeNamed(User $user, string $name): RecurringCharge
{
    return collect(app(RecurringCharges::class)->for($user, $user->activeSpace()->id))->firstOrFail(fn (RecurringCharge $charge): bool => $charge->name === $name);
}

it('sends the last 12 months of a charge, the current one included, with empty months', function () {
    $netflix = detailChargeNamed($this->user, 'Netflix');

    $response = $this->actingAs($this->user)
        ->getJson(route('forecast.recurring-charges.show', $netflix->key))
        ->assertOk();

    $months = $response->json('months');

    expect($months)->toHaveCount(12)
        ->and($months[0])->toBe(['month' => '2025-12', 'amount' => 0, 'count' => 0])
        ->and($months[4])->toBe(['month' => '2026-04', 'amount' => 0, 'count' => 0])
        ->and($months[5])->toBe(['month' => '2026-05', 'amount' => 1499, 'count' => 1])
        ->and($months[11])->toBe(['month' => '2026-11', 'amount' => 1599, 'count' => 1])
        ->and($response->json('total'))->toBe(10693)
        ->and($response->json('lastCharge'))->toBe(1599)
        // Averaged over the seven months since May, not over the whole year.
        ->and($response->json('average'))->toBe(1528);
});

it('lists the charge\'s transactions in the window, newest first, with their account and category', function () {
    $netflix = detailChargeNamed($this->user, 'Netflix');

    $transactions = $this->actingAs($this->user)
        ->getJson(route('forecast.recurring-charges.show', $netflix->key))
        ->assertOk()
        ->json('transactions');

    expect($transactions)->toHaveCount(7)
        ->and(array_column($transactions, 'date'))->toBe(['2026-11-05', '2026-10-05', '2026-09-05', '2026-08-05', '2026-07-05', '2026-06-05', '2026-05-05'])
        ->and($transactions[0])->toMatchArray([
            'description' => 'NETFLIX.COM',
            'accountName' => 'Checking',
            'categoryName' => 'Streaming',
            'amount' => -1599,
            'currencyCode' => 'EUR',
        ]);
});

it('leaves what the charge took before the window out of the months, but still lists it', function () {
    $checking = Transaction::query()->where('description', 'MAPFRE HOGAR')->firstOrFail()->account;
    forecastCharge($checking, '2025-11-12', -30000, 'MAPFRE HOGAR', null, ['creditor_name' => 'Mapfre']);
    $mapfre = detailChargeNamed($this->user, 'Mapfre');

    $response = $this->actingAs($this->user)
        ->getJson(route('forecast.recurring-charges.show', $mapfre->key))
        ->assertOk();

    expect($mapfre->transactionIds)->toHaveCount(5)
        ->and($response->json('transactions'))->toHaveCount(5)
        ->and($response->json('transactions.4.date'))->toBe('2025-11-12')
        ->and($response->json('total'))->toBe(120000)
        ->and(array_column($response->json('months'), 'count'))->toBe([0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 1]);
});

it('shows a yearly charge last paid over a year ago with its payments and last charge', function () {
    $checking = Transaction::query()->where('description', 'MAPFRE HOGAR')->firstOrFail()->account;
    forecastCharge($checking, '2024-12-02', -8900, 'LINEA DIRECTA SEGURO COCHE', attributes: ['creditor_name' => 'Linea Directa']);
    forecastCharge($checking, '2025-11-28', -9400, 'LINEA DIRECTA SEGURO COCHE', attributes: ['creditor_name' => 'Linea Directa']);
    $insurance = detailChargeNamed($this->user, 'Linea Directa');

    $response = $this->actingAs($this->user)
        ->getJson(route('forecast.recurring-charges.show', $insurance->key))
        ->assertOk();

    expect($insurance->frequency->value)->toBe('yearly')
        ->and(array_column($response->json('transactions'), 'date'))->toBe(['2025-11-28', '2024-12-02'])
        ->and($response->json('lastCharge'))->toBe(9400)
        ->and($response->json('total'))->toBe(0)
        ->and($response->json('average'))->toBe(0);
});

it('answers 404 for a charge the user does not pay, another user\'s included', function () {
    $netflix = detailChargeNamed($this->user, 'Netflix');
    $other = User::factory()->onboarded()->paywallSeen()->subscribed()->create(['currency_code' => 'EUR']);
    Feature::for($other)->activate(RecurringChargesInTransactions::class);

    $this->actingAs($this->user)->getJson(route('forecast.recurring-charges.show', str_repeat('a', 40)))->assertNotFound();
    $this->actingAs($other)->getJson(route('forecast.recurring-charges.show', $netflix->key))->assertNotFound();
});

it('is behind the panel\'s flag', function () {
    $netflix = detailChargeNamed($this->user, 'Netflix');
    Feature::for($this->user)->deactivate(RecurringChargesInTransactions::class);

    $this->actingAs($this->user)->getJson(route('forecast.recurring-charges.show', $netflix->key))->assertNotFound();
});

it('asks the guest to log in', function () {
    $this->getJson(route('forecast.recurring-charges.show', str_repeat('a', 40)))->assertUnauthorized();
});

it('takes a refund linked to the charge off what it cost', function () {
    $netflix = detailChargeNamed($this->user, 'Netflix');
    $refund = forecastCharge(Transaction::query()->findOrFail($netflix->transactionIds[0])->account, '2026-11-20', 500, 'NETFLIX.COM REFUND');
    $withRefund = new RecurringCharge(...[...get_object_vars($netflix), 'transactionIds' => [...$netflix->transactionIds, $refund->id]]);

    $history = app(RecurringChargeHistory::class)->of($this->user, $withRefund);

    expect($history['months'][11])->toBe(['month' => '2026-11', 'amount' => 1599 - 500, 'count' => 2])
        ->and($history['total'])->toBe(10693 - 500)
        ->and($history['lastCharge'])->toBe(-500)
        ->and($history['transactions'][0]['amount'])->toBe(500);
});

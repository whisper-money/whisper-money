<?php

use App\Models\Account;
use App\Models\User;
use Illuminate\Support\Facades\Schema;

use function Pest\Laravel\artisan;

/*
 * `app:backfill-user-currency-code` copies the first account's currency onto
 * users without one. `users.currency_code` has been NOT NULL with a USD
 * default since the column was added, so no user can be without one and the
 * command always ends at "nothing to do": a one-off backfill that has already
 * served its purpose.
 */

it('finds no user to backfill, as every user has a currency', function () {
    $user = User::factory()->create(['currency_code' => 'USD']);
    Account::factory()->create(['user_id' => $user->id, 'currency_code' => 'EUR']);

    artisan('app:backfill-user-currency-code')
        ->expectsOutput('Starting currency code backfill...')
        ->expectsOutput('No users found that need currency code backfill.')
        ->doesntExpectOutputToContain('Successfully updated')
        ->assertSuccessful();

    expect($user->fresh()->currency_code)->toBe('USD');
});

it('has nothing to do on an empty database', function () {
    artisan('app:backfill-user-currency-code')
        ->expectsOutput('No users found that need currency code backfill.')
        ->assertSuccessful();
});

it('relies on a column that cannot be null', function () {
    $column = collect(Schema::getColumns('users'))->firstWhere('name', 'currency_code');

    expect($column['nullable'])->toBeFalse()
        ->and(trim((string) $column['default'], "'"))->toBe('USD');
});

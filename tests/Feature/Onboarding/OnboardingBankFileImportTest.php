<?php

use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Bank;
use App\Models\User;
use Carbon\Carbon;

/*
 * The onboarding's "Import a CSV or Excel from my bank" path: an account made
 * for its file, moved to the file's currency when the file names another one,
 * and given its balance by the file instead of a figure typed beforehand.
 */

beforeEach(function () {
    fakeCurrencyApi();
    $this->withoutVite();
    Carbon::setTestNow(Carbon::parse('2026-11-30 12:00:00'));

    $this->user = User::factory()->create([
        'onboarded_at' => null,
        'currency_code' => 'EUR',
        'timezone' => 'UTC',
    ]);
});

afterEach(function () {
    Carbon::setTestNow();
});

it('creates the account for a file with no balance to start from', function () {
    $this->actingAs($this->user)
        ->postJson(route('accounts.store'), [
            'name' => 'Chase Checking',
            'type' => 'checking',
            'currency_code' => 'EUR',
        ])
        ->assertSuccessful();

    $account = Account::query()->where('user_id', $this->user->id)->sole();

    expect(AccountBalance::query()->where('account_id', $account->id)->exists())->toBeFalse();
});

it('moves the account to the currency of its file and keeps its bank', function () {
    $bank = Bank::factory()->create();
    $account = Account::factory()->for($this->user)->create([
        'name' => 'Chase Checking',
        'type' => 'checking',
        'currency_code' => 'EUR',
        'bank_id' => $bank->id,
        'banking_connection_id' => null,
    ]);

    $this->actingAs($this->user)
        ->patchJson(route('accounts.update', $account), [
            'name' => 'Chase Checking',
            'type' => 'checking',
            'currency_code' => 'USD',
            'bank_id' => $bank->id,
        ])
        ->assertRedirect();

    expect($account->fresh())
        ->currency_code->toBe('USD')
        ->bank_id->toBe($bank->id);
});

it('reads no drop once the file balance replaces the figure typed before the import', function () {
    // The dashboard is where the drop was read, once onboarding was done.
    $this->user->update(['onboarded_at' => now()]);

    $account = Account::factory()->for($this->user)->create([
        'type' => 'checking',
        'currency_code' => 'EUR',
        'banking_connection_id' => null,
    ]);

    // Typed in the account form: an approximation of what is there today.
    $this->actingAs($this->user)
        ->postJson(route('api.accounts.balances.store', $account), ['balance_date' => '2026-11-30', 'balance' => 150000])
        ->assertCreated();

    // The file's balance column, one per day it covers.
    foreach (['2026-10-31' => 430000, '2026-11-27' => 438600] as $day => $balance) {
        $this->postJson(route('api.accounts.balances.store', $account), ['balance_date' => $day, 'balance' => $balance])
            ->assertCreated();
    }

    // The newest balance of the file, put over today's typed one.
    $this->postJson(route('api.accounts.balances.store', $account), ['balance_date' => '2026-11-30', 'balance' => 438600])
        ->assertCreated();

    $evolution = $this->get(route('dashboard'), [
        'X-Inertia' => 'true',
        'X-Inertia-Partial-Component' => 'dashboard',
        'X-Inertia-Partial-Data' => 'netWorthEvolution',
    ])->json('props.netWorthEvolution.data');

    $byMonth = collect($evolution)->mapWithKeys(fn (array $point): array => [$point['month'] => $point[$account->id]]);

    expect($byMonth['2026-10'])->toBe(430000)
        ->and($byMonth['2026-11'])->toBe(438600)
        ->and(AccountBalance::query()->where('account_id', $account->id)->whereDate('balance_date', '2026-11-30')->count())->toBe(1);
});

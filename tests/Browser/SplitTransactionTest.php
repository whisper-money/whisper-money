<?php

use App\Enums\AccountType;
use App\Enums\TransactionSource;
use App\Models\Account;
use App\Models\Category;
use App\Models\SavingsGoal;
use App\Models\Transaction;
use App\Models\User;

use function Pest\Laravel\actingAs;

it('splits a transaction into two parts and merges it back', function () {
    $user = User::factory()->onboarded()->create();
    Category::factory()->create(['user_id' => $user->id, 'name' => 'Groceries']);
    $account = Account::factory()->create([
        'user_id' => $user->id,
        'name' => 'Split Account',
        'currency_code' => 'USD',
    ]);

    $original = Transaction::factory()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'category_id' => null,
        'description' => 'SUPERMARKET RUN',
        'amount' => -5000,
        'transaction_date' => now()->toDateString(),
        'currency_code' => 'USD',
        'source' => TransactionSource::EnableBanking,
    ]);

    actingAs($user);

    $page = visit('/transactions');

    // The row opens the edit dialog, which carries the second way into a split.
    $page->assertSee('SUPERMARKET RUN')
        ->click('SUPERMARKET RUN')
        ->waitForText('Edit Transaction', 5)
        ->click('[data-testid="split-transaction"]')
        ->waitForText('Split transaction', 5)
        ->fill('#split-amount-0', '30')
        ->fill('#split-amount-1', '20')
        ->waitForText('All shared out', 5)
        ->click('[data-testid="submit-split"]')
        ->assertDontSee('All shared out')
        // The table shows the parts as soon as the dialog closes.
        ->waitForText('$30.00', 5)
        ->assertSee('$20.00')
        ->assertNoJavascriptErrors();

    expect(Transaction::query()->where('split_parent_id', $original->id)->pluck('amount')->sort()->values()->all())
        ->toBe([-3000, -2000])
        ->and(Transaction::query()->find($original->id))->toBeNull();
});

it('splits from the row menu, the entry point people actually use', function () {
    $user = User::factory()->onboarded()->create();
    Category::factory()->create(['user_id' => $user->id, 'name' => 'Groceries']);
    $account = Account::factory()->create([
        'user_id' => $user->id,
        'name' => 'Menu Account',
        'currency_code' => 'USD',
    ]);

    $original = Transaction::factory()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'category_id' => null,
        'description' => 'CORNER SHOP',
        'amount' => -4000,
        'transaction_date' => now()->toDateString(),
        'currency_code' => 'USD',
        'source' => TransactionSource::EnableBanking,
    ]);

    actingAs($user);

    $page = visit('/transactions');

    $page->assertSee('CORNER SHOP')
        ->click('Open menu')
        ->waitForText('Split', 5)
        ->click('Split')
        ->waitForText('Split transaction', 5)
        ->fill('#split-amount-0', '25')
        ->fill('#split-amount-1', '15')
        ->waitForText('All shared out', 5)
        ->click('[data-testid="submit-split"]')
        ->assertDontSee('All shared out')
        ->waitForText('$25.00', 5)
        ->assertSee('$15.00')
        ->assertNoJavascriptErrors();

    expect(Transaction::query()->where('split_parent_id', $original->id)->pluck('amount')->sort()->values()->all())
        ->toBe([-2500, -1500]);
});

it('shows the parts on a savings goal page, and the original again once merged back', function () {
    $user = User::factory()->onboarded()->create();
    $account = Account::factory()->create([
        'user_id' => $user->id,
        'type' => AccountType::Checking,
        'currency_code' => 'USD',
    ]);
    $goal = SavingsGoal::factory()->create(['user_id' => $user->id, 'name' => 'Trip']);

    $original = Transaction::factory()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'category_id' => null,
        'description' => 'TRAVEL AGENCY',
        'amount' => -4000,
        'transaction_date' => now()->toDateString(),
        'currency_code' => 'USD',
        'source' => TransactionSource::EnableBanking,
    ]);
    $original->labels()->attach($goal->label_id);

    actingAs($user);

    $page = visit("/savings-goals/{$goal->id}");

    // Its rows are held in the page, so they come in again with its props.
    $page->waitForText('TRAVEL AGENCY', 10)
        ->click('Open menu')
        ->waitForText('Split', 5)
        ->click('Split')
        ->waitForText('Split transaction', 5)
        ->fill('#split-amount-0', '25')
        ->fill('#split-amount-1', '15')
        ->waitForText('All shared out', 5)
        ->click('[data-testid="submit-split"]')
        ->waitForText('$25.00', 5)
        ->assertSee('$15.00')
        ->click('Open menu')
        ->waitForText('Merge the split back', 5)
        ->click('Merge the split back')
        ->waitForText('Merge the 2 splits back?', 5)
        ->click('Merge')
        ->waitForText('The split was merged back.', 5)
        ->assertDontSee('$25.00')
        ->assertDontSee('$15.00')
        ->assertNoJavascriptErrors();

    expect(Transaction::query()->find($original->id))->not->toBeNull();
});

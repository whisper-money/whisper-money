<?php

declare(strict_types=1);

use App\Enums\AccountType;
use App\Enums\CategoryType;
use App\Features\TransactionShare;
use App\Models\Account;
use App\Models\Budget;
use App\Models\BudgetPeriod;
use App\Models\Category;
use App\Models\Transaction;
use App\Models\User;
use App\Services\BudgetTransactionService;
use Laravel\Pennant\Feature;

use function Pest\Laravel\actingAs;

/**
 * "My share" end to end: one expense set to 25 % from the transactions table
 * moves every figure that counts it, the dashboard's monthly spending, the
 * cashflow expenses and the budget's spent amount, to a quarter of what they
 * read before.
 */
beforeEach(function (): void {
    config(['subscriptions.enabled' => false]);

    fakeCurrencyApi();
});

it('counts a quarter of an expense everywhere once its share is set to 25 %', function (): void {
    $user = User::factory()->onboarded()->create(['currency_code' => 'USD']);
    Feature::for($user)->activate(TransactionShare::class);

    $account = Account::factory()->create([
        'user_id' => $user->id,
        'name' => 'Main Checking',
        'type' => AccountType::Checking,
        'currency_code' => 'USD',
    ]);
    $groceries = Category::factory()->create([
        'user_id' => $user->id,
        'name' => 'Groceries',
        'type' => CategoryType::Expense,
    ]);
    $budget = Budget::factory()->forCategories($groceries)->create([
        'user_id' => $user->id,
        'name' => 'Food',
    ]);
    BudgetPeriod::factory()->create([
        'budget_id' => $budget->id,
        'start_date' => now()->startOfMonth(),
        'end_date' => now()->endOfMonth(),
        'allocated_amount' => 500000,
    ]);
    // Today, so it lands in the month every page reads; $1,960 is $490 at 25 %.
    $expense = Transaction::factory()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'category_id' => $groceries->id,
        'description' => 'Weekly shop',
        'amount' => -196000,
        'currency_code' => 'USD',
        'transaction_date' => now()->toDateString(),
    ]);
    app(BudgetTransactionService::class)->assignTransaction($expense);

    actingAs($user);

    $cashflow = '/cashflow?period='.now()->format('Y-m');

    visit('/dashboard')
        ->assertSee('so the rows add up to $1,960')
        ->assertNoJavascriptErrors();
    visit($cashflow)
        ->assertSee('Net Cashflow')
        ->assertSee('$1,960')
        ->assertNoJavascriptErrors();
    visit('/budgets')
        ->assertSee('Food')
        ->assertSee('$1,960')
        ->assertNoJavascriptErrors();

    visit('/transactions')
        ->assertSee('Weekly shop')
        ->click('tbody button:has-text("Open menu")')
        ->click('[role="menuitem"]:has-text("My share…")')
        ->assertSee('My share of this transaction')
        ->click('[role="dialog"] button[aria-pressed]:has-text("25%")')
        ->click('[role="dialog"] button:has-text("Save")')
        ->assertDontSee('My share of this transaction')
        ->assertNoJavascriptErrors();

    retry(50, fn () => expect($expense->fresh()->ownership_percentage)->toBe(25.0), 100);

    visit('/dashboard')
        ->assertSee('so the rows add up to $490')
        ->assertDontSee('$1,960')
        ->assertNoJavascriptErrors();
    visit($cashflow)
        ->assertSee('Net Cashflow')
        ->assertSee('$490')
        ->assertDontSee('$1,960')
        ->assertNoJavascriptErrors();
    visit('/budgets')
        ->assertSee('Food')
        ->assertSee('$490')
        ->assertDontSee('$1,960')
        ->assertNoJavascriptErrors();
    // With the flag on the row itself shows the share, so the page needs no
    // hint that rows read more than the totals.
    visit("/budgets/{$budget->id}")
        ->assertSee('Weekly shop')
        ->assertSee('$490')
        ->assertDontSee('Each row shows the full amount')
        ->assertNoJavascriptErrors();
});

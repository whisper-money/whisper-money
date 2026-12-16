<?php

use App\Enums\BudgetNotificationType;
use App\Enums\CategoryType;
use App\Features\TransactionShare;
use App\Jobs\ReassignTransactionsToBudgets;
use App\Mail\BudgetNotificationEmail;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Budget;
use App\Models\BudgetPeriod;
use App\Models\BudgetTransaction;
use App\Models\Category;
use App\Models\Transaction;
use App\Models\User;
use App\Services\BudgetTransactionService;
use App\Support\Money;
use App\Support\OwnershipShare;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Queue;
use Laravel\Pennant\Feature;

/*
 * A transaction can carry its own share of the user, which beats its account's
 * in every figure that weighs an amount by ownership. Balances are the
 * exception: they stay on the account's share.
 */

beforeEach(function () {
    Http::fake();

    $this->user = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $this->actingAs($this->user);
    $this->period = ['from' => now()->startOfMonth()->toDateString(), 'to' => now()->endOfMonth()->toDateString()];
    $this->expense = Category::factory()->create(['user_id' => $this->user->id, 'type' => CategoryType::Expense]);
});

/**
 * The month's expense as every figure family reports it: the cashflow
 * surfaces (aggregated in SQL, weighed in PHP) and the dashboard aggregates
 * (weighed in SQL).
 *
 * @return array<string, int>
 */
function expenseInEveryFigure(object $test): array
{
    $period = $test->period;

    return [
        'summary' => $test->getJson('/api/cashflow/summary?'.http_build_query($period))->assertOk()->json('current.expense'),
        'sankey' => $test->getJson('/api/cashflow/sankey?'.http_build_query($period))->assertOk()->json('total_expense'),
        'breakdown' => $test->getJson('/api/cashflow/breakdown?'.http_build_query([...$period, 'type' => 'expense']))->assertOk()->json('total'),
        'monthly spending' => $test->getJson('/api/dashboard/monthly-spending?'.http_build_query($period))->assertOk()->json('current'),
        'top categories' => $test->getJson('/api/dashboard/top-categories?'.http_build_query($period))->assertOk()->json('0.amount') ?? 0,
    ];
}

describe('figures', function () {
    test('every figure weighs a transaction by its own share first', function (int $accountShare, int|float|null $share, int $amount, int $expected) {
        shareRow(shareAccount($this->user, $accountShare), $this->expense, $amount, $share);

        expect(expenseInEveryFigure($this))->toBe([
            'summary' => $expected,
            'sankey' => $expected,
            'breakdown' => $expected,
            'monthly spending' => $expected,
            'top categories' => $expected,
        ]);
    })->with('transaction shares');

    test('income is weighed by the transaction share too', function () {
        $income = Category::factory()->create(['user_id' => $this->user->id, 'type' => CategoryType::Income]);
        shareRow(shareAccount($this->user, 50), $income, 200000, 30);

        $response = $this->getJson('/api/cashflow/summary?'.http_build_query($this->period))->assertOk();

        expect($response->json('current.income'))->toBe(60000);
    });

    test('rows of one account with different shares are weighed apart', function () {
        $account = shareAccount($this->user, 100);
        shareRow($account, $this->expense, -1000, 50);
        shareRow($account, $this->expense, -1000, 10);
        shareRow($account, $this->expense, -1000, null);

        expect(array_unique(expenseInEveryFigure($this)))->toBe(['summary' => 1600]);
    });

    test('identical shared rows round per row', function () {
        $account = shareAccount($this->user, 100);
        // Half of 1.01 is 0.51 on each row; halving the 2.02 total would give 1.01.
        shareRow($account, $this->expense, -101, 50);
        shareRow($account, $this->expense, -101, 50);

        expect(array_unique(expenseInEveryFigure($this)))->toBe(['summary' => 102]);
    });

    test('the balance stays on the account share whatever the transactions carry', function () {
        $account = shareAccount($this->user, 50, ['ownership_applies_to_balance' => true]);
        shareRow($account, $this->expense, -80000, 0);
        AccountBalance::factory()->create(['account_id' => $account->id, 'balance_date' => now(), 'balance' => 300000]);

        $response = $this->getJson('/api/dashboard/net-worth?'.http_build_query($this->period))->assertOk();

        expect($response->json('current'))->toBe(150000);
    });

    test('the PHP share matches the SQL share', function (int $amount, int|float|null $share, int $expected) {
        expect(OwnershipShare::of($amount, $share))->toBe($expected);
    })->with([
        'full' => [-3333, 100, -3333],
        'null reads as full' => [-3333, null, -3333],
        'none' => [-3333, 0, 0],
        'two decimals' => [-3333, 35.71, -1190],
        'an expense half' => [-2004, 12.5, -251],
        'an income half' => [2004, 12.5, 251],
    ]);
});

/**
 * A budget over this month's expense category with one expense already
 * assigned to it.
 *
 * @return array{account: Account, period: BudgetPeriod, transaction: Transaction}
 */
function shareBudget(object $test, int $accountShare, int|float|null $share, int $amount = -80000): array
{
    $account = shareAccount($test->user, $accountShare);
    $budget = Budget::factory()->forCategories($test->expense)->create(['user_id' => $test->user->id]);
    $period = BudgetPeriod::factory()->create([
        'budget_id' => $budget->id,
        'start_date' => now()->startOfMonth(),
        'end_date' => now()->endOfMonth(),
        'allocated_amount' => 100000,
    ]);
    $transaction = shareRow($account, $test->expense, $amount, $share);

    app(BudgetTransactionService::class)->assignTransaction($transaction);

    return ['account' => $account, 'period' => $period, 'transaction' => $transaction];
}

describe('budgets', function () {
    beforeEach(fn () => Feature::for($this->user)->activate(TransactionShare::class));

    test('a budget snapshot takes the transaction share', function () {
        ['period' => $period] = shareBudget($this, 50, 25);

        expect($period->spentAmount())->toBe(20000);
    });

    test('editing a transaction share re-weighs its budget snapshot, and resetting it inherits again', function () {
        ['period' => $period, 'transaction' => $transaction] = shareBudget($this, 50, null);
        expect($period->spentAmount())->toBe(40000);

        $this->patchJson(route('transactions.update', $transaction), ['ownership_percentage' => 25])->assertOk();
        expect($period->spentAmount())->toBe(20000);

        $this->patchJson(route('transactions.update', $transaction), ['ownership_percentage' => 0])->assertOk();
        expect($period->spentAmount())->toBe(0);

        $this->patchJson(route('transactions.update', $transaction), ['ownership_percentage' => null])->assertOk();
        expect($period->spentAmount())->toBe(40000);
    });

    test('a bulk share edit re-weighs the budget snapshots without waiting for the queue', function () {
        Queue::fake();
        ['account' => $account, 'period' => $period, 'transaction' => $first] = shareBudget($this, 100, null);
        $second = shareRow($account, $this->expense, -20000, null);
        app(BudgetTransactionService::class)->assignTransaction($second);
        expect($period->spentAmount())->toBe(100000);

        $this->patchJson(route('transactions.bulk-update'), [
            'transaction_ids' => [$first->id, $second->id],
            'ownership_percentage' => 50,
        ])->assertOk();
        expect($period->spentAmount())->toBe(50000);

        $this->patchJson(route('transactions.bulk-update'), [
            'transaction_ids' => [$first->id, $second->id],
            'ownership_percentage' => null,
        ])->assertOk();
        expect($period->spentAmount())->toBe(100000);
    });

    test('changing the account share leaves a transaction with its own share alone', function () {
        ['account' => $account, 'period' => $period] = shareBudget($this, 50, 25);

        $account->update(['ownership_percentage' => 100]);

        expect($period->spentAmount())->toBe(20000);
    });

    test('the PHP and SQL budget paths round a two-decimal share identically', function () {
        ['period' => $period, 'transaction' => $transaction] = shareBudget($this, 100, 35.71, amount: -3333);
        expect($period->spentAmount())->toBe(1190);

        // Round-trip through 100% and back so the SQL path recomputes 35.71%.
        $transaction->update(['ownership_percentage' => 100]);
        expect($period->spentAmount())->toBe(3333);

        $transaction->update(['ownership_percentage' => 35.71]);
        expect($period->spentAmount())->toBe(1190);
    });

    test('the budget email shows the transaction share it counted', function (int $accountShare, int|float|null $share, int $amount, int $expected) {
        ['period' => $period, 'transaction' => $transaction] = shareBudget($this, $accountShare, $share, $amount);

        $mail = new BudgetNotificationEmail($this->user, $period->budget, $period->fresh(), BudgetNotificationType::NewTransaction, $transaction->fresh());

        expect($mail->content()->with)
            ->transactionAmountFormatted->toBe(Money::format($expected, 'EUR'))
            ->spentFormatted->toBe(Money::format($expected, 'EUR'))
            ->remainingFormatted->toBe(Money::format(abs(100000 - $expected), 'EUR'))
            ->and($mail->render())->toContain(Money::format($expected, 'EUR'));
    })->with('transaction shares');

    test('reassigning transactions to budgets snapshots their own share', function (int $accountShare, int|float|null $share, int $amount, int $expected) {
        ['account' => $account, 'period' => $period, 'transaction' => $transaction] = shareBudget($this, $accountShare, $share, $amount);
        BudgetTransaction::query()->where('transaction_id', $transaction->id)->delete();
        // A mass account update fires nothing, so the job alone rewrites the snapshot.
        Account::query()->whereKey($account->id)->update(['ownership_percentage' => 10]);

        (new ReassignTransactionsToBudgets([$transaction->id]))->handle(app(BudgetTransactionService::class));

        $inherited = OwnershipShare::of(-$amount, 10);
        expect($period->spentAmount())->toBe($share === null ? $inherited : $expected);
    })->with('transaction shares');

    test('a share edit lets a budget notify again on the next crossing', function () {
        ['period' => $period, 'transaction' => $transaction] = shareBudget($this, 100, null, amount: -120000);
        $period->update(['over_limit_notified' => true, 'close_to_limit_notified' => true]);

        $transaction->update(['ownership_percentage' => 50]);

        expect($period->fresh())
            ->over_limit_notified->toBeFalse()
            ->close_to_limit_notified->toBeFalse();
    });
});

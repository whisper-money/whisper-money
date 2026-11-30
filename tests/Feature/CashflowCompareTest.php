<?php

use App\Enums\CategoryType;
use App\Models\Account;
use App\Models\Category;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Support\Facades\Http;

beforeEach(function () {
    Http::fake();

    $this->user = User::factory()->create();
    $this->actingAs($this->user);
    $this->account = Account::factory()->create(['user_id' => $this->user->id]);

    $this->food = Category::factory()->create(['user_id' => $this->user->id, 'type' => CategoryType::Expense, 'name' => 'Food']);
    $this->restaurants = Category::factory()->create(['user_id' => $this->user->id, 'type' => CategoryType::Expense, 'name' => 'Restaurants', 'parent_id' => $this->food->id]);
    $this->transport = Category::factory()->create(['user_id' => $this->user->id, 'type' => CategoryType::Expense, 'name' => 'Transport']);

    $this->spend = function (Category $category, int $amount, string $date): void {
        Transaction::factory()->create([
            'user_id' => $this->user->id,
            'account_id' => $this->account->id,
            'category_id' => $category->id,
            'amount' => -$amount,
            'transaction_date' => $date,
        ]);
    };
});

test('a custom range compares with the same number of days right before it', function () {
    ($this->spend)($this->restaurants, 1000, '2026-09-20');
    ($this->spend)($this->restaurants, 700, '2026-09-05');

    $this->getJson('/api/cashflow/category?'.http_build_query([
        'from' => '2026-09-15', 'to' => '2026-09-24', 'category_id' => $this->restaurants->id,
    ]))
        ->assertOk()
        ->assertJson([
            'amount' => 1000,
            'previous_amount' => 700,
            'transactions_count' => 1,
            'previous_period' => ['from' => '2026-09-05', 'to' => '2026-09-14'],
        ]);
});

test('the isolated figures of a parent category include its subcategories', function () {
    ($this->spend)($this->restaurants, 1284, '2026-10-10');
    ($this->spend)($this->food, 500, '2026-10-12');
    ($this->spend)($this->transport, 9999, '2026-10-12');
    ($this->spend)($this->restaurants, 962, '2026-07-10');

    $this->getJson('/api/cashflow/category?'.http_build_query([
        'from' => '2026-09-01', 'to' => '2026-11-30', 'category_id' => $this->food->id,
    ]))
        ->assertOk()
        ->assertJson([
            'amount' => 1784,
            'previous_amount' => 962,
            'transactions_count' => 2,
            'previous_period' => ['from' => '2026-06-01', 'to' => '2026-08-31'],
        ]);
});

test('another user\'s category cannot be isolated', function () {
    $foreign = Category::factory()->create(['user_id' => User::factory()->create()->id, 'type' => CategoryType::Expense]);

    $this->getJson('/api/cashflow/category?'.http_build_query([
        'from' => '2026-09-01', 'to' => '2026-11-30', 'category_id' => $foreign->id,
    ]))->assertUnprocessable()->assertJsonValidationErrors('category_id');
});

test('a compared breakdown keeps the categories that only had money in the previous period', function () {
    ($this->spend)($this->food, 2000, '2026-10-10');
    ($this->spend)($this->transport, 1310, '2026-07-10');

    $query = ['from' => '2026-09-01', 'to' => '2026-11-30', 'type' => 'expense'];

    $plain = $this->getJson('/api/cashflow/breakdown?'.http_build_query($query))->assertOk();
    expect(collect($plain->json('data'))->pluck('category_id')->all())->toBe([$this->food->id]);

    $compared = $this->getJson('/api/cashflow/breakdown?'.http_build_query([...$query, 'compare' => 1]))
        ->assertOk()
        ->assertJsonPath('previous_period', ['from' => '2026-06-01', 'to' => '2026-08-31']);

    expect(collect($compared->json('data'))->map(fn (array $row): array => [$row['category_id'], $row['amount'], $row['previous_amount']])->all())
        ->toBe([[$this->food->id, 2000, 0], [$this->transport->id, 0, 1310]]);
});

test('the trend and the sankey can isolate one category with its subcategories', function () {
    ($this->spend)($this->restaurants, 1284, '2026-10-10');
    ($this->spend)($this->transport, 9999, '2026-10-12');

    $this->getJson('/api/cashflow/trend?'.http_build_query([
        'from' => '2026-10-01', 'to' => '2026-10-31', 'category_id' => $this->food->id,
    ]))
        ->assertOk()
        ->assertJsonPath('data.0.expense', 1284);

    $this->getJson('/api/cashflow/sankey?'.http_build_query([
        'from' => '2026-10-01', 'to' => '2026-10-31', 'category_id' => $this->food->id,
    ]))
        ->assertOk()
        ->assertJsonPath('total_expense', 1284)
        ->assertJsonCount(1, 'expense_categories');
});

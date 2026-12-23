<?php

use App\Enums\CategorySource;
use App\Enums\TransactionSource;
use App\Models\Account;
use App\Models\AutomationRule;
use App\Models\Budget;
use App\Models\BudgetPeriod;
use App\Models\BudgetTransaction;
use App\Models\Category;
use App\Models\Label;
use App\Models\SavingsGoal;
use App\Models\Transaction;
use App\Models\User;
use App\Services\BudgetTransactionService;

beforeEach(function () {
    // Factory currencies are random; budget snapshots convert them 1:1.
    fakeCurrencyApi();
    $this->user = User::factory()->create([
        'email_verified_at' => now(),
        'onboarded_at' => now(),
    ]);
    $this->account = Account::factory()->create(['user_id' => $this->user->id]);
    $this->category = Category::factory()->create(['user_id' => $this->user->id]);
});

function splittableTransaction(int $amount = -5340, ?string $description = null): Transaction
{
    return Transaction::factory()->create([
        'user_id' => test()->user->id,
        'account_id' => test()->account->id,
        'category_id' => null,
        'amount' => $amount,
        ...($description === null ? [] : ['description' => $description]),
    ]);
}

it('replaces a transaction with its parts and keeps the original out of sight', function () {
    $original = splittableTransaction();
    $label = Label::factory()->create(['user_id' => $this->user->id]);

    $response = $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [
            ['amount' => -3490, 'category_id' => $this->category->id, 'label_ids' => [$label->id]],
            ['amount' => -1850],
        ],
    ]);

    $response->assertCreated();

    $parts = Transaction::query()->where('split_parent_id', $original->id)->orderBy('amount')->get();

    expect($parts)->toHaveCount(2)
        ->and($parts->sum('amount'))->toBe($original->amount)
        ->and($parts->first()->category_id)->toBe($this->category->id)
        ->and($parts->first()->category_source)->toBe(CategorySource::Manual)
        ->and($parts->first()->labels->pluck('id')->all())->toBe([$label->id])
        ->and($parts->last()->category_id)->toBeNull()
        ->and($parts->last()->category_source)->toBeNull();

    // The original is gone from every list and total, but still on the row.
    expect(Transaction::query()->find($original->id))->toBeNull()
        ->and(Transaction::withTrashed()->find($original->id)->trashed())->toBeTrue();
});

it('keeps the category each part was given, even when an automation rule matches', function () {
    $ruleCategory = Category::factory()->create(['user_id' => $this->user->id]);
    $ruleLabel = Label::factory()->create(['user_id' => $this->user->id]);
    $otherCategory = Category::factory()->create(['user_id' => $this->user->id]);

    $rule = AutomationRule::factory()->create([
        'user_id' => $this->user->id,
        'priority' => 1,
        'rules_json' => ['in' => ['mercadona', ['var' => 'description']]],
        'action_category_id' => $ruleCategory->id,
    ]);
    $rule->labels()->attach($ruleLabel->id);

    $original = splittableTransaction(-5340, 'MERCADONA S.A.');

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [
            ['amount' => -3490, 'category_id' => $this->category->id],
            ['amount' => -1850, 'category_id' => $otherCategory->id],
        ],
    ])->assertCreated();

    $parts = Transaction::query()
        ->where('split_parent_id', $original->id)
        ->with('labels')
        ->orderBy('amount')
        ->get();

    // The rule matches the description, but the user picked these categories a
    // second ago in the dialog — the rule does not get to overwrite them, nor to
    // put its own labels on the parts.
    expect($parts->pluck('category_id')->all())->toBe([$this->category->id, $otherCategory->id])
        ->and($parts->pluck('category_source')->unique()->all())->toBe([CategorySource::Manual])
        ->and($parts->pluck('categorized_by_rule_id')->unique()->all())->toBe([null])
        ->and($parts->pluck('labels')->flatten())->toBeEmpty();
});

it('still lets an automation rule categorize a part left uncategorized on purpose', function () {
    $ruleCategory = Category::factory()->create(['user_id' => $this->user->id]);

    AutomationRule::factory()->create([
        'user_id' => $this->user->id,
        'priority' => 1,
        'rules_json' => ['in' => ['mercadona', ['var' => 'description']]],
        'action_category_id' => $ruleCategory->id,
    ]);

    $original = splittableTransaction(-5340, 'MERCADONA S.A.');

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [
            ['amount' => -3490, 'category_id' => $this->category->id],
            ['amount' => -1850],
        ],
    ])->assertCreated();

    $parts = Transaction::query()->where('split_parent_id', $original->id)->orderBy('amount')->get();

    expect($parts->first()->category_id)->toBe($this->category->id)
        ->and($parts->last()->category_id)->toBe($ruleCategory->id)
        ->and($parts->last()->category_source)->toBe(CategorySource::Rule);
});

it('keeps the dedup fingerprint on the original and off the parts, so a re-sync cannot recreate it', function () {
    $original = Transaction::factory()->enableBanking()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'amount' => -1000,
        'dedup_fingerprint' => 'fingerprint-of-the-original',
        'external_transaction_id' => 'bank-ref-1',
    ]);

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [
            ['amount' => -600],
            ['amount' => -400],
        ],
    ])->assertCreated();

    // What the sync reads to decide "already imported" — it looks at trashed rows.
    $known = $this->account->transactions()->withTrashed()->pluck('dedup_fingerprint')->filter()->values()->all();

    expect($known)->toBe(['fingerprint-of-the-original'])
        ->and(Transaction::query()->where('split_parent_id', $original->id)->pluck('external_transaction_id')->unique()->all())
        ->toBe([null]);
});

it('gives every part the original description, source and date', function () {
    $original = Transaction::factory()->enableBanking()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'amount' => -1000,
        'description' => 'MERCADONA S.A.',
        'transaction_date' => '2026-08-22',
    ]);

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [['amount' => -600], ['amount' => -400]],
    ])->assertCreated();

    $parts = Transaction::query()->where('split_parent_id', $original->id)->get();

    expect($parts->pluck('description')->unique()->all())->toBe(['MERCADONA S.A.'])
        ->and($parts->pluck('source')->unique()->all())->toBe([TransactionSource::EnableBanking])
        ->and($parts->pluck('transaction_date')->map->toDateString()->unique()->all())->toBe(['2026-08-22']);
});

it('refuses splits that do not divide the original', function (array $splits) {
    $original = splittableTransaction(-5340);

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => $splits,
    ])->assertJsonValidationErrors('splits');

    expect(Transaction::query()->find($original->id))->not->toBeNull()
        ->and(Transaction::query()->where('split_parent_id', $original->id)->count())->toBe(0);
})->with([
    'parts that do not add up to the original' => [[['amount' => -3000], ['amount' => -1000]]],
    'a part that moves money the other way' => [[['amount' => -6340], ['amount' => 1000]]],
    'fewer than two parts' => [[['amount' => -5340]]],
    'a part with no amount, even when the rest add up' => [[['amount' => -5340], ['amount' => 0]]],
]);

it('refuses splitting a part again', function () {
    $original = splittableTransaction();

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [['amount' => -3490], ['amount' => -1850]],
    ])->assertCreated();

    $part = Transaction::query()->where('split_parent_id', $original->id)->first();

    $this->actingAs($this->user)->postJson("/transactions/{$part->id}/split", [
        'splits' => [['amount' => -1745], ['amount' => -1745]],
    ])->assertStatus(422);
});

it('refuses to split someone else another user owns', function () {
    $stranger = User::factory()->create(['email_verified_at' => now(), 'onboarded_at' => now()]);

    $original = splittableTransaction();

    $this->actingAs($stranger)->postJson("/transactions/{$original->id}/split", [
        'splits' => [['amount' => -3490], ['amount' => -1850]],
    ])->assertForbidden();
});

it('brings the original back and drops the parts when merging', function () {
    $original = splittableTransaction();

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [['amount' => -3490], ['amount' => -1850]],
    ])->assertCreated();

    $part = Transaction::query()->where('split_parent_id', $original->id)->first();

    $this->actingAs($this->user)
        ->deleteJson("/transactions/{$part->id}/split")
        ->assertSuccessful()
        ->assertJsonPath('data.id', $original->id);

    expect(Transaction::query()->find($original->id))->not->toBeNull()
        ->and(Transaction::query()->find($original->id)->amount)->toBe(-5340)
        ->and(Transaction::query()->where('split_parent_id', $original->id)->count())->toBe(0);
});

it('refuses to merge a transaction that was never split', function () {
    $transaction = splittableTransaction();

    $this->actingAs($this->user)
        ->deleteJson("/transactions/{$transaction->id}/split")
        ->assertStatus(422);
});

it('refuses to delete a single part', function () {
    $original = splittableTransaction();

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [['amount' => -3490], ['amount' => -1850]],
    ])->assertCreated();

    $part = Transaction::query()->where('split_parent_id', $original->id)->first();

    $this->actingAs($this->user)->deleteJson("/transactions/{$part->id}")->assertStatus(422);

    expect(Transaction::query()->find($part->id))->not->toBeNull();
});

it('keeps a part amount locked even when the original was created by hand', function () {
    $original = splittableTransaction();

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [['amount' => -3490], ['amount' => -1850]],
    ])->assertCreated();

    $part = Transaction::query()->where('split_parent_id', $original->id)->where('amount', -3490)->first();

    $this->actingAs($this->user)->patchJson("/transactions/{$part->id}", [
        'amount' => -1,
        'description' => 'Renamed part',
    ])->assertSuccessful();

    expect($part->fresh()->amount)->toBe(-3490)
        ->and($part->fresh()->description)->toBe('Renamed part');
});

it('lists the parts and not the original, with the other parts loaded', function () {
    fakeCurrencyApi();
    $original = splittableTransaction();

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [
            ['amount' => -3490, 'category_id' => $this->category->id],
            ['amount' => -1850],
        ],
    ])->assertCreated();

    $this->actingAs($this->user)
        ->get('/transactions')
        ->assertInertia(function ($page) use ($original) {
            $ids = collect($page->toArray()['props']['transactions']['data'])->pluck('id');
            $rows = collect($page->toArray()['props']['transactions']['data']);

            expect($ids)->not->toContain($original->id)
                ->and($ids)->toHaveCount(2)
                ->and($rows->first()['split_parent_id'])->toBe($original->id)
                ->and($rows->first()['split_siblings'])->toHaveCount(2);
        });
});

it('lists a savings goal\'s split parts with the other parts loaded, so they can be merged back there', function () {
    fakeCurrencyApi();
    $goal = SavingsGoal::factory()->create(['user_id' => $this->user->id]);
    $original = splittableTransaction();
    $original->labels()->attach($goal->label_id);

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [
            ['amount' => -3490, 'label_ids' => [$goal->label_id]],
            ['amount' => -1850, 'label_ids' => [$goal->label_id]],
        ],
    ])->assertCreated();

    $this->actingAs($this->user)
        ->get("/savings-goals/{$goal->id}")
        ->assertInertia(function ($page) use ($original) {
            $rows = collect($page->toArray()['props']['transactions']);

            expect($rows)->toHaveCount(2)
                ->and($rows->first()['split_parent_id'])->toBe($original->id)
                ->and($rows->first()['split_siblings'])->toHaveCount(2);
        });
});

it('moves the budget from the original to the parts, and back again on merge', function () {
    $original = Transaction::factory()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'category_id' => $this->category->id,
        'amount' => -5000,
        'transaction_date' => now()->toDateString(),
    ]);

    $budget = Budget::factory()->forCategories($this->category)->create(['user_id' => $this->user->id]);
    $period = BudgetPeriod::factory()->create([
        'budget_id' => $budget->id,
        'start_date' => now()->subDays(15),
        'end_date' => now()->addDays(15),
    ]);

    app(BudgetTransactionService::class)->assignHistoricalTransactionsToPeriod($period);

    expect(BudgetTransaction::query()->where('transaction_id', $original->id)->exists())->toBeTrue();

    $this->actingAs($this->user)->postJson("/transactions/{$original->id}/split", [
        'splits' => [
            ['amount' => -3000, 'category_id' => $this->category->id],
            ['amount' => -2000, 'category_id' => $this->category->id],
        ],
    ])->assertCreated();

    $partIds = Transaction::query()->where('split_parent_id', $original->id)->pluck('id');

    // The original leaves the budget the moment it is split, and the parts take
    // its place — same money, now counted twice over as two rows.
    expect(BudgetTransaction::query()->where('transaction_id', $original->id)->exists())->toBeFalse()
        ->and(BudgetTransaction::query()->whereIn('transaction_id', $partIds)->count())->toBe(2);

    $this->actingAs($this->user)
        ->deleteJson("/transactions/{$partIds->first()}/split")
        ->assertSuccessful();

    expect(BudgetTransaction::query()->whereIn('transaction_id', $partIds)->count())->toBe(0)
        ->and(BudgetTransaction::query()->where('transaction_id', $original->id)->exists())->toBeTrue();
});

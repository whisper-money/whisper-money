<?php

use App\Enums\AccountType;
use App\Enums\TransactionSource;
use App\Features\TransactionShare;
use App\Models\Account;
use App\Models\Transaction;
use App\Models\User;
use Inertia\Testing\AssertableInertia as Assert;
use Laravel\Pennant\Feature;

use function Pest\Laravel\actingAs;

beforeEach(function () {
    $this->user = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $this->account = Account::factory()->create([
        'user_id' => $this->user->id,
        'type' => AccountType::Checking,
        'currency_code' => 'EUR',
        'ownership_percentage' => 50,
    ]);
    $this->transaction = Transaction::factory()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'amount' => -8_400,
        'currency_code' => 'EUR',
    ]);
});

function enableTransactionShare(): void
{
    Feature::for(test()->user)->activate(TransactionShare::class);
}

describe('with the flag off', function () {
    it('ignores the share on a single edit', function () {
        actingAs($this->user)->patchJson(route('transactions.update', $this->transaction), [
            'ownership_percentage' => 30,
            'notes' => 'Dinner',
        ])->assertOk();

        expect($this->transaction->fresh())
            ->ownership_percentage->toBeNull()
            ->notes->toBe('Dinner');
    });

    it('ignores the share on a bulk edit', function () {
        actingAs($this->user)->patchJson(route('transactions.bulk-update'), [
            'transaction_ids' => [$this->transaction->id],
            'ownership_percentage' => 30,
        ])->assertStatus(400);

        expect($this->transaction->fresh()->ownership_percentage)->toBeNull();
    });

    it('shares the flag as off', function () {
        actingAs($this->user)->withoutVite()->get(route('dashboard'))
            ->assertInertia(fn (Assert $page) => $page->where('features.transactionShare', false));
    });
});

describe('with the flag on', function () {
    beforeEach(fn () => enableTransactionShare());

    it('shares the flag as on', function () {
        actingAs($this->user)->withoutVite()->get(route('dashboard'))
            ->assertInertia(fn (Assert $page) => $page->where('features.transactionShare', true));
    });

    it('sets the share of a single transaction', function (int|float $share) {
        actingAs($this->user)->patchJson(route('transactions.update', $this->transaction), [
            'ownership_percentage' => $share,
        ])->assertOk()->assertJsonPath('data.ownership_percentage', $share);

        expect($this->transaction->fresh()->ownership_percentage)->toBe((float) $share);
    })->with(['none of it' => 0, 'a typed amount' => 35.71, 'all of it' => 100]);

    it('resets the share to the account when set to null', function () {
        $this->transaction->update(['ownership_percentage' => 30]);

        actingAs($this->user)->patchJson(route('transactions.update', $this->transaction), [
            'ownership_percentage' => null,
        ])->assertOk();

        expect($this->transaction->fresh()->ownership_percentage)->toBeNull();
    });

    it('rejects a share outside 0-100 or with more than two decimals', function (mixed $share) {
        actingAs($this->user)->patchJson(route('transactions.update', $this->transaction), [
            'ownership_percentage' => $share,
        ])->assertJsonValidationErrors('ownership_percentage');

        actingAs($this->user)->patchJson(route('transactions.bulk-update'), [
            'transaction_ids' => [$this->transaction->id],
            'ownership_percentage' => $share,
        ])->assertJsonValidationErrors('ownership_percentage');

        expect($this->transaction->fresh()->ownership_percentage)->toBeNull();
    })->with(['above 100' => 100.01, 'negative' => -1, 'three decimals' => 35.714, 'not a number' => 'half']);

    it('sets and resets the share of many transactions at once', function () {
        $other = Transaction::factory()->create([
            'user_id' => $this->user->id,
            'account_id' => $this->account->id,
        ]);

        actingAs($this->user)->patchJson(route('transactions.bulk-update'), [
            'transaction_ids' => [$this->transaction->id, $other->id],
            'ownership_percentage' => 35.71,
        ])->assertOk()->assertJsonPath('count', 2);

        expect($this->transaction->fresh()->ownership_percentage)->toBe(35.71)
            ->and($other->fresh()->ownership_percentage)->toBe(35.71);

        actingAs($this->user)->patchJson(route('transactions.bulk-update'), [
            'transaction_ids' => [$this->transaction->id, $other->id],
            'ownership_percentage' => null,
        ])->assertOk();

        expect($this->transaction->fresh()->ownership_percentage)->toBeNull()
            ->and($other->fresh()->ownership_percentage)->toBeNull();
    });

    it('leaves other users\' transactions alone', function () {
        $stranger = User::factory()->onboarded()->create();
        $theirs = Transaction::factory()->create([
            'user_id' => $stranger->id,
            'account_id' => Account::factory()->create(['user_id' => $stranger->id])->id,
        ]);

        actingAs($this->user)->patchJson(route('transactions.update', $theirs), [
            'ownership_percentage' => 10,
        ])->assertForbidden();

        actingAs($this->user)->patchJson(route('transactions.bulk-update'), [
            'transaction_ids' => [$this->transaction->id, $theirs->id],
            'ownership_percentage' => 10,
        ])->assertForbidden();

        actingAs($this->user)->patchJson(route('transactions.bulk-update'), [
            'filters' => [],
            'ownership_percentage' => 10,
        ])->assertOk();

        expect($theirs->fresh()->ownership_percentage)->toBeNull()
            ->and($this->transaction->fresh()->ownership_percentage)->toBe(10.0);
    });

    it('never moves a manual account balance', function () {
        $this->account->balances()->create(['balance_date' => '2026-04-01', 'balance' => 10_000]);
        $manual = Transaction::factory()->create([
            'user_id' => $this->user->id,
            'account_id' => $this->account->id,
            'source' => TransactionSource::ManuallyCreated,
            'transaction_date' => '2026-04-10',
            'amount' => -2_500,
            'currency_code' => 'EUR',
        ]);

        actingAs($this->user)->patchJson(route('transactions.update', $manual), [
            'ownership_percentage' => 40,
            'update_balance' => true,
        ])->assertOk();

        expect($this->account->balances()->pluck('balance')->all())->toBe([10_000])
            ->and($manual->fresh()->amount)->toBe(-2_500);
    });
});

it('hands a split transaction\'s share down to every part', function () {
    $this->transaction->update(['ownership_percentage' => 35.71]);

    actingAs($this->user)->postJson("/transactions/{$this->transaction->id}/split", [
        'splits' => [['amount' => -5_000], ['amount' => -3_400]],
    ])->assertCreated();

    expect(Transaction::query()->where('split_parent_id', $this->transaction->id)->pluck('ownership_percentage')->all())
        ->toBe([35.71, 35.71]);
});

describe('payload', function () {
    it('serves the override and the share that applies with every row', function () {
        $overridden = Transaction::factory()->create([
            'user_id' => $this->user->id,
            'account_id' => $this->account->id,
            'ownership_percentage' => 35.71,
            'currency_code' => 'EUR',
            'transaction_date' => now()->subDay(),
        ]);
        $this->transaction->update(['transaction_date' => now()->subDays(2)]);

        actingAs($this->user)->withoutVite()->get(route('transactions.index'))
            ->assertInertia(fn (Assert $page) => $page
                ->where('transactions.data.0.id', $overridden->id)
                ->where('transactions.data.0.ownership_percentage', 35.71)
                ->where('transactions.data.0.effective_ownership_percentage', 35.71)
                ->where('transactions.data.0.account.ownership_percentage', 50)
                ->where('transactions.data.1.id', $this->transaction->id)
                ->where('transactions.data.1.ownership_percentage', null)
                ->where('transactions.data.1.effective_ownership_percentage', 50)
                ->etc()
            );
    });

    it('serves the share that applies for one transaction', function () {
        actingAs($this->user)->getJson(route('api.transactions.show', $this->transaction))
            ->assertOk()
            ->assertJsonPath('data.ownership_percentage', null)
            ->assertJsonPath('data.effective_ownership_percentage', 50);
    });

    it('reads a transaction as wholly the user\'s when neither it nor an account says otherwise', function () {
        expect((new Transaction)->effective_ownership_percentage)->toBe(100.0);
    });
});

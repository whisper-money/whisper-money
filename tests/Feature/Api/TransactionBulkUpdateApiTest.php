<?php

use App\Models\Account;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Support\Str;

/*
 * `PATCH /api/transactions/bulk`: rewrites the description and notes of up to
 * 50 of the user's transactions at once (the client used it to store the
 * decrypted text back). The row's other columns are never touched.
 */

beforeEach(function () {
    $this->user = User::factory()->onboarded()->create();
    $this->account = Account::factory()->create(['user_id' => $this->user->id]);
});

function bulkApiTransaction(User $user, Account $account, array $attributes = []): Transaction
{
    return Transaction::factory()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'description' => 'Old description',
        'notes' => 'Old notes',
        'amount' => -1234,
        ...$attributes,
    ]);
}

test('it rewrites the description and notes of each transaction', function () {
    $first = bulkApiTransaction($this->user, $this->account);
    $second = bulkApiTransaction($this->user, $this->account);
    $updatedAt = $first->updated_at->toDateTimeString();

    $this->actingAs($this->user)
        ->patchJson('/api/transactions/bulk', ['transactions' => [
            ['id' => $first->id, 'description' => 'Coffee', 'notes' => 'With Ana'],
            ['id' => $second->id, 'description' => 'Rent', 'notes' => null],
        ]])
        ->assertOk()
        ->assertExactJson(['message' => 'Transactions updated successfully.']);

    $this->assertDatabaseHas('transactions', ['id' => $first->id, 'description' => 'Coffee', 'notes' => 'With Ana', 'amount' => -1234]);
    $this->assertDatabaseHas('transactions', ['id' => $second->id, 'description' => 'Rent', 'notes' => null]);

    expect($first->fresh()->updated_at->toDateTimeString())->toBe($updatedAt);
});

test('it leaves a field out of the update when the item does not send it', function () {
    $transaction = bulkApiTransaction($this->user, $this->account);

    $this->actingAs($this->user)
        ->patchJson('/api/transactions/bulk', ['transactions' => [
            ['id' => $transaction->id, 'notes' => 'Only the notes'],
        ]])
        ->assertOk();

    $this->assertDatabaseHas('transactions', ['id' => $transaction->id, 'description' => 'Old description', 'notes' => 'Only the notes']);
});

test('it drops fields the request does not validate', function () {
    $transaction = bulkApiTransaction($this->user, $this->account);

    $this->actingAs($this->user)
        ->patchJson('/api/transactions/bulk', ['transactions' => [
            ['id' => $transaction->id, 'description' => 'New', 'amount' => 1, 'user_id' => User::factory()->create()->id],
        ]])
        ->assertOk();

    $this->assertDatabaseHas('transactions', [
        'id' => $transaction->id,
        'description' => 'New',
        'amount' => -1234,
        'user_id' => $this->user->id,
    ]);
});

test('it refuses the whole batch when one transaction is not the user\'s', function () {
    $own = bulkApiTransaction($this->user, $this->account);
    $otherUser = User::factory()->create();
    $foreign = bulkApiTransaction($otherUser, Account::factory()->create(['user_id' => $otherUser->id]));

    $this->actingAs($this->user)
        ->patchJson('/api/transactions/bulk', ['transactions' => [
            ['id' => $own->id, 'description' => 'Mine'],
            ['id' => $foreign->id, 'description' => 'Not mine'],
        ]])
        ->assertForbidden()
        ->assertJsonPath('message', 'Some transactions do not belong to the authenticated user.');

    $this->assertDatabaseHas('transactions', ['id' => $own->id, 'description' => 'Old description']);
    $this->assertDatabaseHas('transactions', ['id' => $foreign->id, 'description' => 'Old description']);
});

test('it refuses an id that matches no transaction', function () {
    $this->actingAs($this->user)
        ->patchJson('/api/transactions/bulk', ['transactions' => [
            ['id' => (string) Str::uuid(), 'description' => 'Ghost'],
        ]])
        ->assertForbidden();
});

test('it refuses a deleted transaction', function () {
    $transaction = bulkApiTransaction($this->user, $this->account);
    $transaction->delete();

    $this->actingAs($this->user)
        ->patchJson('/api/transactions/bulk', ['transactions' => [
            ['id' => $transaction->id, 'description' => 'Back'],
        ]])
        ->assertForbidden();
});

test('it validates the batch', function (Closure $payload, array $errors) {
    $this->actingAs($this->user)
        ->patchJson('/api/transactions/bulk', $payload())
        ->assertUnprocessable()
        ->assertJsonValidationErrors($errors);
})->with([
    'no transactions' => [fn () => [], ['transactions']],
    'an empty list' => [fn () => ['transactions' => []], ['transactions']],
    'not a list' => [fn () => ['transactions' => 'all'], ['transactions']],
    'more than 50' => [fn () => ['transactions' => array_fill(0, 51, ['id' => (string) Str::uuid()])], ['transactions']],
    'no id' => [fn () => ['transactions' => [['description' => 'x']]], ['transactions.0.id']],
    'an id that is not a uuid' => [fn () => ['transactions' => [['id' => '42']]], ['transactions.0.id']],
    'a description that is not a string' => [fn () => ['transactions' => [['id' => (string) Str::uuid(), 'description' => 12]]], ['transactions.0.description']],
    'a null description' => [fn () => ['transactions' => [['id' => (string) Str::uuid(), 'description' => null]]], ['transactions.0.description']],
    'notes that are not a string' => [fn () => ['transactions' => [['id' => (string) Str::uuid(), 'notes' => ['x']]]], ['transactions.0.notes']],
]);

test('it needs a signed-in user', function () {
    $this->patchJson('/api/transactions/bulk', ['transactions' => [['id' => (string) Str::uuid()]]])
        ->assertUnauthorized();
});

/*
 * Current behaviour, and a bug: an item with nothing but its id builds an
 * UPDATE with an empty SET, which MySQL rejects, so the request ends in a 500.
 * Reported in the PR that added this test, to be fixed on `main`; this test
 * changes with that fix.
 */
test('an item with only its id fails the request with a server error', function () {
    $transaction = bulkApiTransaction($this->user, $this->account);

    $this->actingAs($this->user)
        ->patchJson('/api/transactions/bulk', ['transactions' => [['id' => $transaction->id]]])
        ->assertInternalServerError();

    $this->assertDatabaseHas('transactions', ['id' => $transaction->id, 'description' => 'Old description', 'notes' => 'Old notes']);
});

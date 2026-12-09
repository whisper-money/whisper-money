<?php

use App\Contracts\BankingProviderInterface;
use App\Enums\AccountType;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\Account;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Support\Facades\Queue;

beforeEach(function () {
    config([
        'services.enablebanking.app_id' => 'test-app-id',
        'services.enablebanking.private_key_path' => '/tmp/fake-key.pem',
        'services.enablebanking.redirect_url' => 'https://example.com/callback',
    ]);
});

function onboardedUser(): User
{
    return User::factory()->onboarded()->create();
}

/**
 * @param  list<string>  $uids
 */
function fakeSessionAccounts(array $uids): void
{
    test()->mock(BankingProviderInterface::class, function ($mock) use ($uids) {
        $mock->shouldReceive('getSession')->andReturn([
            'status' => 'AUTHORIZED',
            'accounts' => array_map(fn (string $uid): array => ['uid' => $uid], $uids),
        ]);
    });
}

test('index renders the manage page with synced and available accounts', function () {
    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);

    Account::factory()->for($user)->create([
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'uid-1',
        'currency_code' => 'EUR',
    ]);
    Account::factory()->for($user)->create([
        'banking_connection_id' => null,
        'currency_code' => 'EUR',
    ]);

    $this->actingAs($user)
        ->get(route('open-banking.connection-accounts.index', $connection))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->component('open-banking/manage-accounts')
            ->has('syncedAccounts', 1)
            ->has('availableAccounts', 1)
            ->where('discoveredAccounts', null)
        );
});

test('refresh discovers bank accounts that are not yet synced', function () {
    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);

    Account::factory()->for($user)->create([
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'synced-uid',
    ]);

    $this->mock(BankingProviderInterface::class, function ($mock) {
        $mock->shouldReceive('getSession')->andReturn([
            'status' => 'AUTHORIZED',
            'accounts' => [
                ['uid' => 'synced-uid'],
                ['uid' => 'new-uid'],
            ],
        ]);
        $mock->shouldReceive('getAccount')->with('new-uid')->andReturn([
            'uid' => 'new-uid',
            'account_id' => ['iban' => 'ES9999999999999999999999'],
            'currency' => 'EUR',
            'name' => 'Savings',
        ]);
    });

    $this->actingAs($user)
        ->get(route('open-banking.connection-accounts.index', [$connection, 'refresh' => 1]))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->has('discoveredAccounts', 1)
            ->where('discoveredAccounts.0.uid', 'new-uid')
            ->where('discoveredAccounts.0.name', 'Savings')
            ->where('discoveredAccounts.0.iban', 'ES9999999999999999999999')
        );
});

test('refresh does not offer an account a sibling connection on the same session already syncs', function () {
    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id, 'session_id' => 'shared-session']);
    $sibling = BankingConnection::factory()->create(['user_id' => $user->id, 'session_id' => 'shared-session']);

    Account::factory()->for($user)->create([
        'banking_connection_id' => $sibling->id,
        'external_account_id' => 'sibling-uid',
    ]);

    $this->mock(BankingProviderInterface::class, function ($mock) {
        $mock->shouldReceive('getSession')->andReturn([
            'status' => 'AUTHORIZED',
            'accounts' => [['uid' => 'sibling-uid']],
        ]);
        $mock->shouldNotReceive('getAccount');
    });

    $this->actingAs($user)
        ->get(route('open-banking.connection-accounts.index', [$connection, 'refresh' => 1]))
        ->assertOk()
        ->assertInertia(fn ($page) => $page->has('discoveredAccounts', 0));
});

test('map create adds a new synced account and dispatches a sync', function () {
    Queue::fake();
    fakeSessionAccounts(['new-uid']);

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Test Bank',
    ]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'new-uid',
            'action' => 'create',
            'name' => 'New Checking',
            'currency' => 'EUR',
            'iban' => 'ES1111111111111111111111',
        ])
        ->assertRedirect();

    $this->assertDatabaseHas('accounts', [
        'user_id' => $user->id,
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'new-uid',
        'name' => 'New Checking',
        'currency_code' => 'EUR',
        'iban' => 'ES1111111111111111111111',
    ]);

    Queue::assertPushed(SyncBankingConnectionJob::class);
});

test('map create stores the user currency when the bank reports the XXX placeholder', function (?string $reported) {
    Queue::fake();
    fakeSessionAccounts(['xxx-uid']);

    $user = User::factory()->onboarded()->create(['currency_code' => 'MXN']);
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), array_filter([
            'bank_account_uid' => 'xxx-uid',
            'action' => 'create',
            'name' => 'Checking',
            'currency' => $reported,
        ]))
        ->assertRedirect();

    expect(Account::query()->where('external_account_id', 'xxx-uid')->sole()->currency_code)->toBe('MXN');
    expect($user->refresh()->currency_code)->toBe('MXN');
})->with(['XXX' => 'XXX', 'lowercase xxx' => 'xxx', 'missing' => null]);

test('map create does not give the shared bank a logo from an unknown host', function () {
    Queue::fake();
    fakeSessionAccounts(['new-uid']);

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'aspsp_name' => 'Unlisted Logo Bank',
        'aspsp_logo' => 'https://example.com/logo.png',
    ]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'new-uid',
            'action' => 'create',
            'name' => 'New Checking',
            'currency' => 'EUR',
        ])
        ->assertSessionHasNoErrors()
        ->assertRedirect();

    expect(Bank::query()->where('name', 'Unlisted Logo Bank')->whereNull('user_id')->sole()->logo)->toBeNull();
});

test('map link moves syncing to another account and unlinks the previous one', function () {
    Queue::fake();

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);

    $source = Account::factory()->for($user)->create([
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'uid-1',
        'iban' => 'ES2222222222222222222222',
        'currency_code' => 'EUR',
    ]);
    $target = Account::factory()->for($user)->create([
        'banking_connection_id' => null,
        'currency_code' => 'EUR',
        'type' => AccountType::Checking->value,
    ]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'uid-1',
            'action' => 'link',
            'existing_account_id' => $target->id,
        ])
        ->assertRedirect();

    expect($target->refresh())
        ->banking_connection_id->toBe($connection->id)
        ->external_account_id->toBe('uid-1')
        ->iban->toBe('ES2222222222222222222222')
        ->and($target->linked_at)->not->toBeNull();

    expect($source->refresh())
        ->banking_connection_id->toBeNull()
        ->external_account_id->toBeNull();
});

test('unlink stops syncing but keeps the account and its transactions', function () {
    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);

    $account = Account::factory()->for($user)->create([
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'uid-1',
    ]);
    $transaction = Transaction::factory()->for($account)->create(['user_id' => $user->id]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.unlink', [$connection, $account]))
        ->assertRedirect();

    expect($account->refresh())
        ->banking_connection_id->toBeNull()
        ->external_account_id->toBeNull();

    $this->assertDatabaseHas('accounts', ['id' => $account->id, 'deleted_at' => null]);
    $this->assertDatabaseHas('transactions', ['id' => $transaction->id]);
});

test('index is forbidden for another user\'s connection', function () {
    $user = onboardedUser();
    $connection = BankingConnection::factory()->create([
        'user_id' => User::factory()->onboarded()->create()->id,
    ]);

    $this->actingAs($user)
        ->get(route('open-banking.connection-accounts.index', $connection))
        ->assertForbidden();
});

test('unlink rejects an account that does not belong to the connection', function () {
    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);
    $account = Account::factory()->for($user)->create([
        'banking_connection_id' => null,
    ]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.unlink', [$connection, $account]))
        ->assertNotFound();
});

test('map link rejects a non-transactional target account', function () {
    fakeSessionAccounts(['uid-x']);

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);
    $loan = Account::factory()->for($user)->create([
        'banking_connection_id' => null,
        'currency_code' => 'EUR',
        'type' => AccountType::Loan->value,
    ]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'uid-x',
            'action' => 'link',
            'existing_account_id' => $loan->id,
        ])
        ->assertStatus(422);
});

test('map rejects a bank account the connection\'s session does not cover', function () {
    Queue::fake();
    fakeSessionAccounts(['session-uid']);

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'other-uid',
            'action' => 'create',
            'name' => 'Checking',
        ])
        ->assertSessionHasErrors('bank_account_uid');

    $this->assertDatabaseMissing('accounts', ['external_account_id' => 'other-uid']);
    Queue::assertNothingPushed();
});

test('map reads the session\'s accounts_data when the bank returns it', function () {
    Queue::fake();

    $this->mock(BankingProviderInterface::class, function ($mock) {
        $mock->shouldReceive('getSession')->andReturn([
            'status' => 'AUTHORIZED',
            'accounts' => [],
            'accounts_data' => [['uid' => 'data-uid']],
        ]);
    });

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'data-uid',
            'action' => 'create',
            'name' => 'Checking',
        ])
        ->assertSessionHasNoErrors();

    $this->assertDatabaseHas('accounts', [
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'data-uid',
    ]);
});

test('map refuses when the bank session cannot be read', function () {
    Queue::fake();

    $this->mock(BankingProviderInterface::class, function ($mock) {
        $mock->shouldReceive('getSession')->andThrow(new RuntimeException('Provider unavailable'));
    });

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'new-uid',
            'action' => 'create',
            'name' => 'Checking',
        ])
        ->assertSessionHasErrors('bank_account_uid');

    $this->assertDatabaseMissing('accounts', ['external_account_id' => 'new-uid']);
    Queue::assertNothingPushed();
});

test('map rejects a new bank account on a connection without a bank session', function () {
    Queue::fake();

    $this->mock(BankingProviderInterface::class, function ($mock) {
        $mock->shouldNotReceive('getSession');
    });

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create([
        'user_id' => $user->id,
        'session_id' => null,
    ]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'new-uid',
            'action' => 'create',
            'name' => 'Checking',
        ])
        ->assertSessionHasErrors('bank_account_uid');

    $this->assertDatabaseMissing('accounts', ['external_account_id' => 'new-uid']);
});

test('map link moves an account the connection already syncs without asking the bank', function () {
    Queue::fake();

    $this->mock(BankingProviderInterface::class, function ($mock) {
        $mock->shouldNotReceive('getSession');
    });

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);
    Account::factory()->for($user)->create([
        'banking_connection_id' => $connection->id,
        'external_account_id' => 'held-uid',
    ]);
    $target = Account::factory()->for($user)->create([
        'banking_connection_id' => null,
        'type' => AccountType::Checking->value,
    ]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'held-uid',
            'action' => 'link',
            'existing_account_id' => $target->id,
        ])
        ->assertSessionHasNoErrors();

    expect($target->refresh()->external_account_id)->toBe('held-uid');
});

test('map rejects a bank account another connection of the user syncs', function () {
    Queue::fake();
    fakeSessionAccounts(['own-uid']);

    $user = onboardedUser();
    $connection = BankingConnection::factory()->create(['user_id' => $user->id]);
    $otherConnection = BankingConnection::factory()->create(['user_id' => $user->id]);
    Account::factory()->for($user)->create([
        'banking_connection_id' => $otherConnection->id,
        'external_account_id' => 'other-connection-uid',
    ]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'other-connection-uid',
            'action' => 'create',
            'name' => 'Checking',
        ])
        ->assertSessionHasErrors('bank_account_uid');
});

test('map asks to reconnect before adding an account from an inactive connection', function () {
    Queue::fake();

    $this->mock(BankingProviderInterface::class, function ($mock) {
        $mock->shouldNotReceive('getSession');
    });

    $user = onboardedUser();
    $connection = BankingConnection::factory()->expired()->create(['user_id' => $user->id]);

    $this->actingAs($user)
        ->post(route('open-banking.connection-accounts.map', $connection), [
            'bank_account_uid' => 'new-uid',
            'action' => 'create',
            'name' => 'Checking',
        ])
        ->assertSessionHasErrors(['bank_account_uid' => __('Reconnect this bank to add accounts from it.')]);

    $this->assertDatabaseMissing('accounts', ['external_account_id' => 'new-uid']);
});

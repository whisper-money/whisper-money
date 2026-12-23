<?php

use App\Enums\TransactionSource;
use App\Mcp\Servers\WhisperMoneyServer;
use App\Mcp\Tools\SearchTransactions;
use App\Models\Account;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Transactions\TransactionWriter;
use App\Services\TransactionSplitter;
use Illuminate\Support\Facades\DB;

use function Pest\Laravel\actingAs;
use function Pest\Laravel\withHeaders;

function sourceDescriptionMigration(): object
{
    return require database_path('migrations/2026_12_21_093257_add_source_description_to_transactions_table.php');
}

it('backfills source_description from description, soft-deleted rows included, without touching filled ones', function () {
    $pending = Transaction::factory()->imported()->create(['description' => 'MERCADONA 1234']);
    $deleted = Transaction::factory()->imported()->create(['description' => 'ENDESA']);
    $deleted->delete();
    $renamed = Transaction::factory()->imported()->create(['description' => 'Groceries', 'source_description' => 'LIDL 99']);
    DB::table('transactions')->whereIn('id', [$pending->id, $deleted->id])->update(['source_description' => null]);

    sourceDescriptionMigration()->up();

    expect(DB::table('transactions')->where('id', $pending->id)->value('source_description'))->toBe('MERCADONA 1234')
        ->and(DB::table('transactions')->where('id', $deleted->id)->value('source_description'))->toBe('ENDESA')
        ->and(DB::table('transactions')->where('id', $renamed->id)->value('source_description'))->toBe('LIDL 99');
});

it('records the description a row arrived with unless the insert set its own', function () {
    $transaction = Transaction::factory()->imported()->create(['description' => 'AMAZON EU']);
    $explicit = Transaction::factory()->imported()->create(['description' => 'Amazon', 'source_description' => 'AMZN MKTP']);

    expect($transaction->fresh()->source_description)->toBe('AMAZON EU')
        ->and($explicit->fresh()->source_description)->toBe('AMZN MKTP');
});

it('fills source_description on a row the per-account import posts', function () {
    $user = User::factory()->create();
    $account = Account::factory()->create(['user_id' => $user->id]);

    $response = actingAs($user)->postJson(route('transactions.store'), [
        'account_id' => $account->id,
        'description' => 'TPV COMPRA CARREFOUR',
        'transaction_date' => '2026-01-15',
        'amount' => -2500,
        'currency_code' => 'EUR',
        'source' => TransactionSource::Imported->value,
    ])->assertCreated();

    expect($response->json('data.source_description'))->toBe('TPV COMPRA CARREFOUR')
        ->and(Transaction::query()->findOrFail($response->json('data.id'))->source_description)->toBe('TPV COMPRA CARREFOUR');
});

it('keeps a manual row in sync when its description changes, on the web and through the writer', function () {
    $user = User::factory()->create();
    $account = Account::factory()->create(['user_id' => $user->id]);
    $web = Transaction::factory()->create(['user_id' => $user->id, 'account_id' => $account->id, 'description' => 'Cash']);
    $api = Transaction::factory()->create(['user_id' => $user->id, 'account_id' => $account->id, 'description' => 'Cash']);

    actingAs($user)->patchJson(route('transactions.update', $web), ['description' => 'Cash at the market'])->assertOk();
    app(TransactionWriter::class)->update($api, ['description' => 'Taxi'], false);

    expect($web->fresh())->source_description->toBe('Cash at the market')->isDescriptionEdited()->toBeFalse()
        ->and($api->fresh())->source_description->toBe('Taxi')->isDescriptionEdited()->toBeFalse();
});

it('leaves the source description of a non-manual row alone when its description changes', function () {
    $transaction = Transaction::factory()->enableBanking()->create(['description' => 'BIZUM ENVIADO 123']);

    $transaction->update(['description' => 'Dinner with Ana']);

    expect($transaction->fresh())
        ->source_description->toBe('BIZUM ENVIADO 123')
        ->isDescriptionEdited()->toBeTrue()
        ->sourceDescriptionOrDescription()->toBe('BIZUM ENVIADO 123');
});

it('falls back to the description while the backfill has not reached a row', function () {
    $transaction = Transaction::factory()->imported()->create(['description' => 'NETFLIX']);
    DB::table('transactions')->where('id', $transaction->id)->update(['source_description' => null]);

    expect($transaction->fresh())
        ->sourceDescriptionOrDescription()->toBe('NETFLIX')
        ->isDescriptionEdited()->toBeFalse();
});

it('gives every split part the original source description', function () {
    $user = User::factory()->create();
    $account = Account::factory()->create(['user_id' => $user->id]);
    $original = Transaction::factory()->imported()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'description' => 'Weekly shop',
        'source_description' => 'MERCADONA VALENCIA',
        'amount' => -10_000,
        'category_id' => null,
    ]);

    $parts = app(TransactionSplitter::class)->split($original, [['amount' => -6_000], ['amount' => -4_000]]);

    expect($parts->map(fn (Transaction $part) => $part->fresh()->source_description)->all())
        ->toBe(['MERCADONA VALENCIA', 'MERCADONA VALENCIA']);
});

it('exposes source_description through the public API and the MCP server', function () {
    $user = User::factory()->create();
    $account = Account::factory()->create(['user_id' => $user->id]);
    Transaction::factory()->imported()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'description' => 'Spotify',
        'source_description' => 'SPOTIFY P1234ABCD',
    ]);

    withHeaders(apiV1Bearer($user))
        ->getJson('/api/v1/transactions')
        ->assertOk()
        ->assertJsonPath('data.0.description', 'Spotify')
        ->assertJsonPath('data.0.source_description', 'SPOTIFY P1234ABCD');

    WhisperMoneyServer::actingAs($user)
        ->tool(SearchTransactions::class, ['query' => 'Spotify'])
        ->assertOk()
        ->assertSee('SPOTIFY P1234ABCD');
});

it('treats the text the legacy bulk endpoint writes as the source description', function () {
    $user = User::factory()->create();
    $transaction = Transaction::factory()->imported()->create(['user_id' => $user->id, 'description' => 'encrypted-blob']);

    actingAs($user)->patchJson(route('api.transactions.bulk-update'), [
        'transactions' => [['id' => $transaction->id, 'description' => 'MERCADONA 1234']],
    ])->assertOk();

    expect($transaction->fresh())
        ->description->toBe('MERCADONA 1234')
        ->source_description->toBe('MERCADONA 1234');
});

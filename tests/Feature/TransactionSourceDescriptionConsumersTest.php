<?php

use App\Events\TransactionCreated;
use App\Events\TransactionUpdated;
use App\Models\Account;
use App\Models\AutomationRule;
use App\Models\Category;
use App\Models\Transaction;
use App\Models\User;
use App\Services\AutomationRuleService;
use App\Services\Forecast\DescriptionFingerprint;
use App\Services\TransactionDuplicateMatcher;
use App\Services\Transactions\TransactionSearch;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Event;

use function Pest\Laravel\actingAs;

beforeEach(function () {
    $this->user = User::factory()->onboarded()->create();
    $this->account = Account::factory()->create(['user_id' => $this->user->id]);
});

/**
 * An imported row the user renamed after it arrived.
 *
 * @param  array<string, mixed>  $attributes
 */
function renamedImportedTransaction(Account $account, string $original, string $renamed, array $attributes = []): Transaction
{
    $transaction = Transaction::factory()->imported()->create([
        'user_id' => $account->user_id,
        'account_id' => $account->id,
        'description' => $original,
        ...$attributes,
    ]);
    $transaction->update(['description' => $renamed]);

    return $transaction->fresh();
}

it('still flags a renamed imported row as a duplicate when the same file comes in again', function () {
    renamedImportedTransaction($this->account, 'TPV COMPRA MERCADONA 1234', 'Groceries', [
        'transaction_date' => '2026-01-15',
        'amount' => -2500,
    ]);

    actingAs($this->user)->postJson('/api/transactions/check-duplicates', [
        'account_id' => $this->account->id,
        'transactions' => [
            ['transaction_date' => '2026-01-15', 'amount' => -2500, 'description' => 'TPV COMPRA MERCADONA 1234'],
            ['transaction_date' => '2026-01-15', 'amount' => -2500, 'description' => 'Groceries'],
        ],
    ])->assertOk()->assertJson(['duplicates' => [true, false]]);
});

it('falls back to the description for a row the backfill has not reached', function () {
    $transaction = Transaction::factory()->imported()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'transaction_date' => '2026-01-15',
        'amount' => -2500,
        'description' => 'ENDESA RECIBO',
    ]);
    DB::table('transactions')->where('id', $transaction->id)->update(['source_description' => null]);

    expect(app(TransactionDuplicateMatcher::class)->flag($this->account, [
        ['transaction_date' => '2026-01-15', 'amount' => -2500, 'description' => 'ENDESA RECIBO'],
    ]))->toBe([true]);
});

it('matches a rule on the original text after the user renames the transaction', function () {
    Event::fake([TransactionCreated::class, TransactionUpdated::class]);
    $rule = AutomationRule::factory()->create([
        'user_id' => $this->user->id,
        'rules_json' => ['in' => ['mercadona', ['var' => 'description']]],
        'action_category_id' => Category::factory()->create(['user_id' => $this->user->id])->id,
    ]);
    $renamed = renamedImportedTransaction($this->account, 'TPV COMPRA MERCADONA 1234', 'Groceries', ['category_id' => null]);
    $renamedToMatch = renamedImportedTransaction($this->account, 'BIZUM ENVIADO', 'Mercadona with Ana', ['category_id' => null]);
    $service = app(AutomationRuleService::class);

    expect($service->ruleMatches($rule, $renamed))->toBeTrue()
        ->and($service->ruleMatches($rule, $renamedToMatch))->toBeFalse();

    actingAs($this->user)->getJson(route('automation-rules.matches', $rule))
        ->assertOk()
        ->assertJsonPath('total', 1)
        ->assertJsonPath('data.0.id', $renamed->id);
});

it('keeps a renamed charge in its recurring group', function () {
    $months = collect(['2026-09-01', '2026-10-01', '2026-11-01'])->map(fn (string $date): Transaction => Transaction::factory()->imported()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'transaction_date' => $date,
        'amount' => -1599,
        'description' => 'NETFLIX.COM '.$date,
        'creditor_name' => null,
    ]));
    $months[1]->update(['description' => 'Movies subscription']);

    $groups = app(DescriptionFingerprint::class)->groups($months->map->fresh()->all());

    expect($groups)->toHaveCount(1)
        ->and($groups[0][0])->toBe('netflix com')
        ->and($groups[0][1])->toHaveCount(3);
});

it('finds a renamed transaction by either text', function (string $search) {
    fakeCurrencyApi();
    $renamed = renamedImportedTransaction($this->account, 'TPV COMPRA MERCADONA 1234', 'Weekly groceries');
    Transaction::factory()->imported()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'description' => 'Gas Station',
    ]);

    actingAs($this->user)->get(route('transactions.index', ['search' => $search]))
        ->assertInertia(fn ($page) => $page->has('transactions.data', 1)->where('transactions.data.0.id', $renamed->id));

    expect(app(TransactionSearch::class)->query($this->user, $this->user->activeSpace(), ['query' => $search])->pluck('transactions.id')->all())
        ->toBe([$renamed->id]);
})->with(['the edited text' => 'groceries', 'the original text' => 'mercadona']);

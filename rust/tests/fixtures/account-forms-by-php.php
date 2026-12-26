<?php

/*
 * What the settings forms that create and edit an account take and refuse, for
 * `account_forms_parity.rs`: random users with no account yet or with some of every type (one
 * connected to a bank, one deleted, properties free, taken and without details, loans with and
 * without their terms) who send random payloads, most of them wrong somewhere. Each answer is kept
 * with the rows it left, in the language of its user.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/account-forms-by-php.php \
 *         > rust/tests/fixtures/account-forms-by-php.json
 */

use App\Enums\AccountType;
use App\Models\Account;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261224);
config(['app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array', 'subscriptions.enabled' => false, 'logging.default' => 'null']);
Queue::fake();

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};

// How often a field is right, out of a hundred: set for each request.
$mood = (object) ['right' => 60];
$date = fn (): mixed => $maybe($mood->right) ? '20'.mt_rand(10, 26).'-0'.mt_rand(1, 3).'-'.sprintf('%02d', mt_rand(1, 9)) : $pick([
    '2026-01-05T10:00:00', '2026-01-05T23:30:00-05:00', '2026/01/05', '01/02/2026', '05.01.2026', '20260105', 20260105, '2026-02-30', '10 September 2025', 'yesterday', 'today', 'tomorrow', '@1767571200', 1767571200, 1.5,
    '1899-12-31', '1900-01-01', '2026-03-10', '2026-03-11', '9999-12-31', '2026-01', '2026', 'not a date', '0000-00-00', '', null, true, false, [], ['2026-01-05'],
]);
$integer = fn (): mixed => $maybe($mood->right) ? mt_rand(0, 50_000) : $pick([0, -1, '12', ' 12 ', '+5', '-7', '007', '1.0', 1.0, 1.5, '1e3', 1e3, 'abc', '', null, true, false, [], [1], 1e14, '9999999999999999999']);
$number = fn (): mixed => $maybe($mood->right) ? mt_rand(0, 100) / 4 : $pick([0, '3.5', ' 3.5 ', '3.4567', 99.999, 100, 100.01, -100, -100.5, '1e1', 'abc', '', null, true, [], 99_999_999.99, 100_000_000, '-0', '.5', '5.']);
$text = fn (): mixed => $maybe($mood->right) ? $pick(['Main', '  Home  ', 'Café ☕', 'x']) : $pick(['', '   ', null, 5, true, [], ['a'], str_repeat('é', 255), str_repeat('a', 501), str_repeat('a', 2001), '0']);
$currency = fn (): mixed => $maybe($mood->right) ? $pick(['EUR', 'USD']) : $pick(['eur', 'BTC', 'XXX', 123, '', null, [], true]);

$worlds = [];
for ($index = 0; $index < 10; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    $start = Carbon::parse('2026-03-10 12:00:00');
    Carbon::setTestNow($start);
    [$user, $other] = User::factory()->count(2)->create(['currency_code' => 'GBP', 'locale' => ['en', 'es', 'fr'][$index % 3], 'timezone' => $pick([null, 'America/New_York', 'Asia/Tokyo'])])->all();
    $banks = Bank::factory()->count(2)->create();
    $new = fn (AccountType $type, array $attributes = []): Account => Account::factory()->create(['user_id' => $user->id, 'type' => $type, 'currency_code' => 'EUR', 'bank_id' => $banks[0]->id, 'banking_connection_id' => null, ...$attributes]);
    $foreignProperty = $new(AccountType::RealEstate, ['user_id' => $other->id]);
    $foreignLoan = $new(AccountType::Loan, ['user_id' => $other->id]);
    $accounts = ['foreign' => $foreignProperty];
    $connection = null;
    // One world in five starts with no account: its first one sets the user's currency.
    if ($index % 5 !== 0) {
        $connection = BankingConnection::factory()->create(['user_id' => $user->id]);
        $accounts += [
            'checking' => $new(AccountType::Checking), 'savings' => $new(AccountType::Savings, ['bank_id' => null]), 'card' => $new(AccountType::CreditCard),
            'connected' => $new(AccountType::Checking, ['banking_connection_id' => $connection->id, 'external_account_id' => 'ext']),
            'free' => $new(AccountType::RealEstate), 'taken' => $new(AccountType::RealEstate), 'bare' => $new(AccountType::RealEstate),
            'loan' => $new(AccountType::Loan), 'bare loan' => $new(AccountType::Loan), 'deleted' => $new(AccountType::Loan), 'deleted property' => $new(AccountType::RealEstate),
        ];
        $accounts['card']->creditCardDetail()->create(['credit_limit' => 5_000]);
        foreach (['free', 'taken', 'deleted property'] as $name) {
            $accounts[$name]->realEstateDetail()->create(['property_type' => 'residential', 'purchase_date' => '2026-01-05', 'linked_loan_account_id' => $name === 'taken' ? $accounts['loan']->id : null]);
        }
        $accounts['loan']->loanDetail()->create(['annual_interest_rate' => 3, 'loan_term_months' => 120, 'start_date' => '2026-01-05', 'original_amount' => 90_000]);
        DB::table('accounts')->whereIn('id', [$accounts['deleted']->id, $accounts['deleted property']->id])->update(['deleted_at' => $start]);
    }

    $userIds = [$user->id, $other->id];
    $accountIds = DB::table('accounts')->whereIn('user_id', $userIds)->pluck('id')->all();
    $spaceIds = DB::table('spaces')->whereIn('owner_id', $userIds)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds), $insert('spaces', 'id', $spaceIds), $insert('space_user', 'space_id', $spaceIds), $insert('banks', 'id', $banks->pluck('id')->all()),
        $connection === null ? null : $insert('banking_connections', 'id', [$connection->id]),
        $insert('accounts', 'id', $accountIds), $insert('real_estate_details', 'account_id', $accountIds), $insert('loan_details', 'account_id', $accountIds), $insert('credit_card_details', 'account_id', $accountIds),
    ]));

    /** Every account of the user's with its detail and balances, but for the ids each side makes up. */
    $state = fn (): array => [
        'currency' => DB::table('users')->where('id', $user->id)->value('currency_code'),
        'accounts' => DB::table('accounts')->where('user_id', $user->id)->selectRaw(
            "concat_ws('|', name, lower(coalesce(bank_id, '-')), currency_code, type, ownership_percentage, ownership_applies_to_balance, coalesce(space_id, '-'), created_at, updated_at, "
            ."coalesce((select concat_ws('~', property_type, coalesce(address, '-'), coalesce(purchase_price, '-'), coalesce(purchase_date, '-'), coalesce(area_value, '-'), coalesce(area_unit, '-'), coalesce(notes, '-'), coalesce(revaluation_percentage, '-'), coalesce((select name from accounts as loans where loans.id = linked_loan_account_id), '-'), updated_at) from real_estate_details where account_id = accounts.id), '-'), "
            ."coalesce((select concat_ws('~', annual_interest_rate, loan_term_months, start_date, original_amount, updated_at) from loan_details where account_id = accounts.id), '-'), "
            ."coalesce((select concat_ws('~', coalesce(credit_limit, '-'), coalesce(statement_closing_date, '-'), updated_at) from credit_card_details where account_id = accounts.id), '-'), "
            ."coalesce((select concat_ws('~', count(*), min(balance_date), max(balance_date), sum(balance), coalesce(sum(invested_amount), '-')) from account_balances where account_id = accounts.id), '-')) as line",
        )->pluck('line')->sort()->values()->all(),
    ];

    $anId = fn (array $names, array $wrong): mixed => $maybe($mood->right) && isset($accounts[$names[0]]) ? $accounts[$pick($names)]->id : $pick([...$wrong, (string) Str::uuid(), 'nope', null, null, '', 5, true, [], ['x']]);
    $bankId = fn (): mixed => $maybe($mood->right) ? $pick([$banks[0]->id, $banks[0]->id, $banks[1]->id, null]) : $pick([(string) Str::uuid(), 'nope', '', 5, true, [], ['x'], strtoupper($banks[0]->id)]);
    $ownDetails = [
        'real_estate' => [
            'property_type' => fn (): mixed => $maybe($mood->right) ? $pick(['residential', 'commercial']) : $pick(['castle', '', null, 5, []]), 'address' => $text, 'purchase_price' => $integer, 'purchase_date' => $date, 'area_value' => $number,
            'area_unit' => fn (): mixed => $maybe($mood->right) ? $pick(['sqm', 'acres']) : $pick(['m2', '', null, 5, []]), 'linked_loan_account_id' => fn (): mixed => $anId(['loan', 'bare loan', 'deleted'], [$foreignLoan->id, $foreignProperty->id]), 'notes' => $text, 'revaluation_percentage' => $number,
        ],
        'loan' => [
            'annual_interest_rate' => $number, 'loan_term_months' => fn (): mixed => $maybe($mood->right) ? mt_rand(1, 600) : $pick([0, 601, '12', 1.5, 'x', '', null, []]), 'loan_start_date' => $date, 'original_amount' => $integer,
            'linked_real_estate_account_id' => fn (): mixed => $anId(['free', 'free', 'taken', 'bare', 'deleted property'], [$foreignProperty->id]),
        ],
        'credit_card' => ['credit_limit' => fn (): mixed => $maybe($mood->right) ? mt_rand(1, 9_000) : $pick([0, -1, '12', 'x', '', null, [], 1_000_000_000_000_000, 1_000_000_000_000_001]), 'statement_closing_date' => $date, 'payment_due_date' => $date],
    ];

    $steps = [];
    for ($minute = 0; $minute < 80; $minute++) {
        Carbon::setTestNow($start->copy()->addMinutes($minute));
        $mood->right = $pick([60, 97, 100]);
        $creating = $maybe(55) || count($accounts) === 1;
        $target = $creating ? null : $accounts[$maybe(92) ? $pick(array_values(array_diff(array_keys($accounts), ['foreign', 'deleted', 'deleted property']))) : $pick(array_keys($accounts))];
        // An edit usually keeps the type, as the form sends it back.
        $type = $target !== null && $maybe(80) ? $target->type->value : $pick(['checking', 'savings', 'investment', 'credit_card', 'real_estate', 'real_estate', 'real_estate', 'loan', 'loan', 'loan', 'others']);
        // An array for a type is a 500 in PHP (it reads it as text), and a 422 here.
        $payload = [
            'name' => $maybe($mood->right) ? 'Account '.$minute : $text(), 'bank_id' => $target?->banking_connection_id !== null && $maybe($mood->right) ? $target->bank_id : $bankId(),
            'currency_code' => $target?->banking_connection_id !== null && $maybe($mood->right) ? 'EUR' : $currency(), 'type' => $maybe($mood->right) ? $type : $pick(['nonsense', '', null, 5, true]),
        ];
        $optional = $creating ? ['balance' => $integer, 'invested_amount' => $integer]
            : ['ownership_percentage' => fn (): mixed => $maybe($mood->right) ? $pick([1, 50, '33', 100]) : $pick([0, 101, 1.5, 'x', '', null, []]), 'ownership_applies_to_balance' => fn (): mixed => $maybe($mood->right) ? $pick([true, false, 1, 0, '1', '0']) : $pick(['true', 'x', '', null, []])];
        // Mostly the type's own detail, now and then another's, which is left out of it.
        $optional += $maybe(90) ? ($ownDetails[$type] ?? []) : $ownDetails[$pick(array_keys($ownDetails))];
        // Rarely wrong everywhere: most payloads get to be written.
        $kept = $pick([30, 60, 95]);
        foreach ($optional as $field => $value) {
            if ($maybe($kept)) {
                $payload[$field] = $value();
            }
        }
        $payload = array_filter($payload, fn (): bool => $maybe(max($mood->right, 97)));
        [$method, $path] = $creating ? ['POST', '/settings/accounts'] : ['PATCH', '/settings/accounts/'.$target->id];

        Cache::flush();
        app('auth')->forgetGuards();
        $client->flushHeaders();
        app('session')->flush();
        $client->actingAs($user->fresh());
        $response = $client->json($method, $path, $payload, [], JSON_PRESERVE_ZERO_FRACTION);
        $status = $response->getStatusCode();
        $errors = $status === 302 ? session('errors')?->getBag('default')->toArray() : null;

        $steps[] = [
            'at' => now()->toIso8601ZuluString(), 'method' => $method, 'uri' => $path, 'body' => json_encode($payload === [] ? (object) [] : $payload, JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR),
            'status' => $status, 'answer' => $status >= 500 || $status === 404 || $status === 302 ? $errors : $response->json(), 'state' => $status === 422 ? null : $state(),
        ];
    }

    $worlds[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

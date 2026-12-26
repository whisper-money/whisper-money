<?php

/*
 * What the forms behind the transactions page, the balances dialog and the importer take and
 * refuse, for `ledger_forms_parity.rs`: random users with accounts of several types, categories,
 * labels (archived, deleted and someone else's) and transactions of every source, parts of a split
 * included, who send random payloads, most of them wrong somewhere: dates in every spelling PHP
 * reads, fields of another type, missing, null and empty ones, and fields the row locks. Each
 * answer, in the language of its user, is kept with the rows it left.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ledger-forms-by-php.php \
 *         > rust/tests/fixtures/ledger-forms-by-php.json
 */

use App\Enums\AccountType;
use App\Models\Account;
use App\Models\Category;
use App\Models\Label;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261223);
config(['app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array', 'subscriptions.enabled' => false, 'logging.default' => 'null']);

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};

$date = fn (): mixed => $maybe(45) ? '2026-0'.mt_rand(1, 9).'-'.sprintf('%02d', mt_rand(1, 28)) : $pick([
    '2026-01-05T10:00:00', '2026-01-05 23:59:59', '2026-01-05T23:30:00-05:00', '2026-01-05T10:00:00Z', '2026/01/05', '01/02/2026', '31/01/2026', '5-1-2026', '05.01.2026', '20260105', 20260105, '2026-1-5', '2026-02-30', '2026-13-01',
    '10 September 2026', 'September 10, 2026', 'Sat, 10 Jan 2026 10:00:00 +0000', '10 Sep', 'tomorrow', 'now', '+1 week', '2026-01-05 +1 week', 'monday next week', '@1767571200', '1767571200', 1767571200, 1.5, '2026-W02-1', '2026.010',
    '1899-12-31', '1900-01-01', '9999-12-31', '10000-01-01', '20026-01-05', '0026-01-05', '26-01-05', '2026-01', '2026', 2026, 'not a date', '0000-00-00', '2026-00-10', ' 2026-01-05 ', '', null, true, false, [], ['2026-01-05'], '2026-01-05x', '2026-01-05 25:00',
]);
$integer = fn (): mixed => $maybe(60) ? mt_rand(-50_000, 50_000) : $pick([0, '12', ' 12 ', '+5', '-7', '007', '1.0', 1.0, 1.5, '1.5', '1e3', 1e3, 'abc', '', null, true, false, [], [1], '0', '-0', 12.0, 1e13, 1e14, 1e19, '9999999999999999999']);
$text = fn (): mixed => $maybe(60) ? $pick(['Coffee', '  Rent  ', 'Café ☕', 'x']) : $pick(['', '   ', null, 5, 1.5, true, false, [], ['a'], str_repeat('a', 255), str_repeat('é', 255), str_repeat('a', 256), '0', 0]);
$currency = fn (): mixed => $maybe(70) ? 'EUR' : $pick(['eur', 'EU', 'EURO', '€€€', 123, 12, '', null, [], ['a', 'b', 'c'], true, 'USD']);

$worlds = [];
for ($index = 0; $index < 10; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    $start = Carbon::parse('2026-03-10 12:00:00');
    Carbon::setTestNow($start);
    [$user, $other] = User::factory()->count(2)->create(['currency_code' => 'EUR', 'locale' => ['en', 'es', 'fr'][$index % 3], 'timezone' => $pick([null, 'America/New_York', 'Asia/Tokyo'])])->all();
    $accounts = collect([AccountType::Checking, AccountType::Investment, AccountType::CreditCard, AccountType::Savings])
        ->map(fn (AccountType $type): Account => Account::factory()->create(['user_id' => $user->id, 'type' => $type, 'currency_code' => 'EUR', 'banking_connection_id' => null]));
    $deletedAccount = Account::factory()->create(['user_id' => $user->id, 'type' => AccountType::Checking, 'currency_code' => 'EUR', 'banking_connection_id' => null]);
    $foreignAccount = Account::factory()->create(['user_id' => $other->id, 'type' => $pick([AccountType::Checking, AccountType::CreditCard]), 'banking_connection_id' => null]);
    $categories = Category::factory()->count(2)->create(['user_id' => $user->id]);
    $foreignCategory = Category::factory()->create(['user_id' => $other->id]);
    $label = fn (string $name, array $attributes): Label => Label::factory()->create(['name' => $name, 'user_id' => $user->id, 'space_id' => $user->current_space_id, ...$attributes]);
    $labels = [
        'live' => $label('Live', []), 'second' => $label('Second', []), 'archived' => $label('Archived', ['archived_at' => $start]),
        'deleted' => $label('Deleted', ['deleted_at' => $start, 'archived_at' => $start]),
        'foreign' => $label('Foreign', ['user_id' => $other->id, 'space_id' => $other->current_space_id]),
        'foreign archived' => $label('Foreign archived', ['user_id' => $other->id, 'space_id' => $other->current_space_id, 'archived_at' => $start]),
    ];
    $row = fn (array $attributes): Transaction => Transaction::factory()->create([
        'user_id' => $user->id, 'account_id' => $accounts[$pick([0, 0, 1, 2])]->id, 'category_id' => null, 'currency_code' => 'EUR', 'transaction_date' => '2026-0'.mt_rand(1, 3).'-0'.mt_rand(1, 9),
        'amount' => mt_rand(-9_000, 9_000), 'description' => $pick(['Coffee', 'Rent', 'Coffee  Shop']), 'notes' => null, 'creditor_name' => null, 'debtor_name' => null, ...$attributes,
    ]);
    $rows = [];
    foreach (['manually_created', 'manually_created', 'imported', 'enablebanking'] as $source) {
        $rows[] = $row(['source' => $source, 'external_transaction_id' => $maybe(50) ? 'ext-'.count($rows) : null]);
    }
    $parent = $row(['source' => 'manually_created', 'amount' => 900]);
    foreach ([400, 500] as $amount) {
        $rows[] = $row(['source' => 'manually_created', 'amount' => $amount, 'split_parent_id' => $parent->id, 'account_id' => $parent->account_id]);
    }
    $parent->delete();
    $rows[1]->labels()->attach($labels['archived']->id);
    $foreignRow = $row(['user_id' => $other->id, 'account_id' => $foreignAccount->id, 'source' => 'manually_created']);
    foreach (['2026-01-31', '2026-02-28'] as $day) {
        foreach ([0, 1] as $account) {
            $accounts[$account]->balances()->create(['balance_date' => $day, 'balance' => mt_rand(1, 90_000), 'invested_amount' => $account === 1 ? 500 : null, 'derived' => true]);
        }
    }
    DB::table('accounts')->where('id', $deletedAccount->id)->update(['deleted_at' => $start]);

    $userIds = [$user->id, $other->id];
    $transactionIds = DB::table('transactions')->whereIn('user_id', $userIds)->pluck('id')->all();
    $accountIds = DB::table('accounts')->whereIn('user_id', $userIds)->pluck('id')->all();
    $spaceIds = DB::table('spaces')->whereIn('owner_id', $userIds)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds), $insert('spaces', 'id', $spaceIds), $insert('space_user', 'space_id', $spaceIds),
        $insert('banks', 'id', DB::table('accounts')->whereIn('id', $accountIds)->pluck('bank_id')->filter()->unique()->values()->all()),
        $insert('accounts', 'id', $accountIds), $insert('account_balances', 'account_id', $accountIds),
        $insert('categories', 'user_id', $userIds), $insert('labels', 'user_id', $userIds),
        $insert('transactions', 'id', $transactionIds), $insert('label_transaction', 'transaction_id', $transactionIds),
    ]));

    /** Every row of the user's, but for the ids each side makes up. */
    $state = fn (): array => [
        'transactions' => DB::table('transactions')->where('user_id', $user->id)->selectRaw(
            "concat_ws('|', lower(account_id), lower(coalesce(category_id, '-')), coalesce(category_source, '-'), description, coalesce(source_description, '-'), transaction_date, coalesce(source_date, '-'), amount, coalesce(ownership_percentage, '-'), currency_code, coalesce(notes, '-'), coalesce(creditor_name, '-'), coalesce(debtor_name, '-'), source, coalesce(external_transaction_id, '-'), coalesce(space_id, '-'), updated_at, "
            ."coalesce((select group_concat(labels.name order by labels.name) from label_transaction join labels on labels.id = label_id where transaction_id = transactions.id), '-')) as line",
        )->pluck('line')->sort()->values()->all(),
        'balances' => DB::table('account_balances')->whereIn('account_id', $accountIds)->selectRaw(
            "concat_ws('|', account_id, balance_date, balance, coalesce(invested_amount, '-'), derived, updated_at) as line",
        )->pluck('line')->sort()->values()->all(),
    ];

    $anId = fn (array $mine, array $wrong): mixed => $maybe(65) ? $pick($mine) : $pick([...$wrong, (string) Str::uuid(), 'nope', null, '', 5, true]);
    $accountId = fn (): mixed => $anId($accounts->pluck('id')->all(), [$foreignAccount->id, $deletedAccount->id]);
    // Not for an account: PHP then loses the balance it should move, as Eloquent matches ids by case.
    $categoryId = fn (): mixed => $anId($categories->pluck('id')->all(), [$foreignCategory->id, strtoupper($categories[0]->id)]);
    $labelIds = fn (): mixed => $maybe(15) ? $pick([null, [], '', 'x', 5, true, [null], [[]], [''], ['x'], [5]])
        : array_map(fn (): mixed => $maybe(90) ? $pick(['live', 'live', 'live', 'second', 'archived', 'deleted', 'foreign', 'foreign archived']) : 'nope', range(1, mt_rand(1, 3)));
    $sentLabels = function () use ($labelIds, $labels, $maybe): mixed {
        $ids = $labelIds();

        $ids = is_array($ids) && $ids !== [] && $maybe(10) ? [...array_slice($ids, 1), 'k' => $ids[0]] : $ids;

        return is_array($ids) ? array_map(fn (mixed $name): mixed => is_string($name) && isset($labels[$name]) ? $labels[$name]->id : $name, array_unique($ids, SORT_REGULAR)) : $ids;
    };
    /** Keeps each field of a payload with these odds, so some are missing. */
    $some = fn (array $fields, int $percent): array => array_map(fn (Closure $value): mixed => $value(), array_filter($fields, fn (): bool => $maybe($percent)));
    /** The other fields of a payload well filled in, so one wrong field doesn't hide the rest. */
    $valid = fn (array $fields, array $right): array => array_map(
        fn (Closure $value, string $field): mixed => $maybe(75) && array_key_exists($field, $right) ? $right[$field] : $value(), $fields, array_keys($fields),
    );
    $keyed = fn (array $fields, array $right): array => array_combine(array_keys($fields), $valid($fields, $right));

    $steps = [];
    for ($number = 0; $number < 90; $number++) {
        Carbon::setTestNow($start->copy()->addMinutes($number));
        $roll = mt_rand(1, 100);
        $fields = [
            'account_id' => $accountId, 'category_id' => $categoryId, 'description' => $text, 'transaction_date' => $date, 'amount' => $integer, 'currency_code' => $currency,
            'notes' => $text, 'creditor_name' => $text, 'debtor_name' => $text, 'label_ids' => $sentLabels,
        ];
        $update = fn (): array => $maybe(50) ? ['update_balance' => $pick([true, false, 1, '1', 'yes', 'on', 0, null, 'x'])] : [];
        [$method, $path, $payload] = match (true) {
            $roll <= 35 => ['POST', '/transactions', (function () use ($keyed, $fields, $accounts, $pick, $maybe, $text, $update): array {
                $payload = $keyed([...$fields, 'source' => fn (): mixed => $pick(['manually_created', 'imported', 'wise', 'bank', '', null, 5]), 'external_transaction_id' => $text, 'id' => fn (): mixed => $pick(['nope', (string) Str::uuid(), null, 5])], [
                    'account_id' => $accounts[0]->id, 'category_id' => null, 'description' => 'New', 'amount' => 100, 'currency_code' => 'EUR', 'notes' => null, 'creditor_name' => null, 'debtor_name' => null, 'label_ids' => null, 'source' => $pick(['manually_created', 'imported']), 'external_transaction_id' => null, 'id' => (string) Str::uuid(),
                ]);

                return [...array_filter($payload, fn (): bool => $maybe(94)), ...$update()];
            })()],
            $roll <= 65 => ['PATCH', '/transactions/'.($maybe(4) ? $foreignRow : $pick($rows))->id, [...$some(['transaction_date' => $date], 30), ...$some([...$fields, 'ownership_percentage' => fn (): mixed => $pick([null, 50, '33.33', 101, 'x', 12.345])], 30), ...$update()]],
            $roll <= 80 => ['POST', '/api/accounts/'.($maybe(6) ? $foreignAccount : $accounts->random(1)->first())->id.'/balances', array_filter([
                'balance_date' => $date(), 'balance' => $maybe(75) ? 700 : $integer(), 'invested_amount' => $maybe(50) ? 600 : $integer(),
            ], fn (): bool => $maybe(85))],
            $roll <= 90 => ['POST', '/api/accounts/'.($maybe(6) ? $foreignAccount : $accounts->random(1)->first())->id.'/balances/bulk', $maybe(12) ? ['balances' => $pick([null, [], 'x', ['a' => ['balance_date' => '2026-01-01', 'balance' => 1]], [1 => ['balance_date' => '2026-01-01', 'balance' => 1]], ['x'], [null], [[]]])] : [
                'balances' => array_map(fn (): array => array_filter(['balance_date' => $maybe(70) ? '2026-01-0'.mt_rand(1, 9) : $date(), 'balance' => $maybe(80) ? 5 : $integer(), 'invested_amount' => $maybe(80) ? 9 : $integer()], fn (): bool => $maybe(94)), range(1, mt_rand(1, 3))),
            ]],
            default => ['POST', '/api/transactions/check-duplicates', array_filter([
                'account_id' => $maybe(85) ? $accounts[$pick([0, 1, 2])]->id : $accountId(),
                'transactions' => $maybe(10) ? $pick([null, [], 'x', ['a' => ['transaction_date' => '2026-01-01', 'amount' => 1, 'description' => 'x']], ['x'], [null]]) : array_map(function () use ($pick, $rows, $maybe, $date, $integer, $text): array {
                    $like = $pick($rows);
                    $day = $like->transaction_date->format('Y-m-d');

                    return array_filter([
                        'transaction_date' => $maybe(80) ? $pick([$day, $day, $day.'T10:00:00', str_replace('-', '/', $day)]) : $date(), 'amount' => $maybe(85) ? $pick([$like->amount, (string) $like->amount]) : $integer(),
                        'description' => $maybe(85) ? $pick([$like->description, mb_strtoupper($like->description), 'coffee shop']) : $text(), 'external_id' => $maybe(85) ? $pick([null, 'ext-0', 'ext-3']) : $text(),
                    ], fn (): bool => $maybe(96));
                }, range(1, mt_rand(1, 4))),
            ], fn (): bool => $maybe(97))],
        };

        Cache::flush();
        app('auth')->forgetGuards();
        $client->flushHeaders();
        $client->actingAs($user->fresh());
        $response = $client->json($method, $path, $payload, [], JSON_PRESERVE_ZERO_FRACTION);
        $status = $response->getStatusCode();

        $steps[] = [
            'at' => now()->toIso8601ZuluString(), 'method' => $method, 'uri' => $path, 'body' => json_encode($payload === [] ? (object) [] : $payload, JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR),
            'status' => $status, 'answer' => $status >= 500 || $status === 404 ? null : $response->json(), 'state' => $status === 422 ? null : $state(),
        ];
    }

    $worlds[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

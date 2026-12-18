<?php

/*
 * What PHP's sync services make of random accounts, for `banking_sync_parity.rs`: an account's
 * transactions imported (`TransactionSyncService::sync()` with a random window, strategy, page budget
 * and daily balances on or off), its balance stored (`BalanceSyncService::sync()`) and its daily
 * balances walked backwards (`calculateHistoricalBalances()`), in random sequences with Enable
 * Banking answering from canned replies. Recorded per step: what the call returned or the kind of
 * failure it raised, what was sent to the provider (method and URL), how many `TransactionCreated`
 * events it dispatched, and the account's movements, balances and pagination marker afterwards.
 *
 * No provider is reached: every outbound request is answered by the fake, and one past the replies
 * gets a 404. Each account is at a bank that formats or keys transactions its own way (BBVA, N26,
 * Bankinter in Portugal and Spain) or another, in a currency of 0, 2 or 3 decimals, maybe unkeyed,
 * maybe mid-backfill, with movements the bank sent before (some deleted, some keyed only on an
 * upper-cased id), imported or hand-entered ones, and balances the bank, the walk or the user wrote.
 * The bank answers with pages drawn from a pool of transactions (so they repeat, across pages and
 * runs), with errors (a refused period, an opaque 400, 401, 429, 5xx), by timing out, or with
 * payloads it shouldn't send (not JSON, wrong shapes, odd continuation keys, missing fields).
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/banking-sync-by-php.php \
 *         > rust/tests/fixtures/banking-sync-by-php.json
 */

use App\Enums\TransactionSource;
use App\Events\TransactionCreated;
use App\Exceptions\Banking\ExpiredBankingSessionException;
use App\Exceptions\Banking\InaccessibleBankAccountException;
use App\Exceptions\Banking\TransientBankingProviderException;
use App\Exceptions\Banking\WrongTransactionsPeriodException;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Banking\BalanceSyncService;
use App\Services\Banking\EnableBankingProvider;
use App\Services\Banking\TransactionDescriptionFormatter;
use App\Services\Banking\TransactionFingerprint;
use App\Services\Banking\TransactionSyncService;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Http\Client\RequestException;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Event;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261220);
Carbon::setTestNow('2026-12-01 10:20:00');
Event::fake([TransactionCreated::class]);

$key = openssl_pkey_new(['private_key_bits' => 2048, 'private_key_type' => OPENSSL_KEYTYPE_RSA]);
openssl_pkey_export($key, $pem);
$keyPath = 'storage/framework/enable-banking-'.getmypid().'.pem';
file_put_contents(base_path($keyPath), $pem);
config([
    'services.enablebanking.enabled' => true,
    'services.enablebanking.app_id' => 'test-app-id',
    'services.enablebanking.private_key_path' => $keyPath,
    'services.enablebanking.redirect_url' => 'https://example.com/callback',
]);

/** The provider's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to the provider. */
$sent = [];
// The shared scenarios fake every request with a 404 first: start over with these replies only.
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent) {
    $sent[] = ['method' => $request->method(), 'url' => $request->url()];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status']),
    };
});

$provider = new EnableBankingProvider('test-app-id', $keyPath);
$transactionSync = new TransactionSyncService($provider, new TransactionDescriptionFormatter);
$balanceSync = new BalanceSyncService($provider);

$day = fn (int $from, int $to): string => '2026-'.sprintf('%02d-%02d', ...($from <= 0 ? [10, 31 + mt_rand($from, min($to, 0))] : [11, mt_rand($from, $to)]));
$withoutNulls = fn (array $fields): array => array_filter($fields, fn (mixed $value): bool => $value !== null);

/** One transaction as a bank sends it, most fields maybe missing or odd. */
$transaction = function (int $number) use ($pick, $maybe, $day, $withoutNulls): array {
    $remittance = $pick([
        ['Grocery Store Purchase'],
        ['ADEUDO DE ENDESA // PAGO DE ADEUDO DIRECTO SEPA', 'N 2026041001476680'],
        ['/TXT/D|CONDIS SANT JUST DESV07/07/26|20260714'],
        ['/TXT/H|#RECOBRO RECIBO VISA'],
        ['Line one', 'Line two'],
        [],
        ['café  au   lait'],
    ]);

    return $withoutNulls([
        'transaction_id' => $maybe(40) ? $pick(["tx-{$number}", "TX-{$number}", "tx-{$number}"]) : ($maybe(10) ? $pick([7, '']) : null),
        'entry_reference' => $maybe(45) ? $pick(["ref-{$number}", $day(1, 28).'.'.mt_rand(0, 3), Str::uuid()->toString(), '000000000000777TAB0400'.$number]) : null,
        'status' => $maybe(70) ? $pick(['BOOK', 'BOOK', 'BOOK', 'PDNG', 'OTHR', 'HOLD', 'RJCT']) : null,
        'booking_date' => $maybe(90) ? $day(-20, 30) : null,
        'transaction_date' => $maybe(30) ? $day(1, 28) : null,
        'value_date' => $maybe(30) ? $day(1, 28) : null,
        'transaction_amount' => $maybe(95) ? $withoutNulls([
            'amount' => $pick([sprintf('%d.%02d', mt_rand(0, 900), mt_rand(0, 99)), sprintf('%d.%02d', mt_rand(0, 900), mt_rand(0, 99)), mt_rand(1, 50000) / 100, mt_rand(1, 400), '1,234.50', '-15.10', 'n/a', null]),
            'currency' => $maybe(85) ? $pick(['EUR', 'EUR', 'USD', 'JPY', 'KWD', '']) : null,
        ]) : null,
        'credit_debit_indicator' => $maybe(92) ? $pick(['DBIT', 'DBIT', 'CRDT', 'dbit']) : null,
        'creditor' => $maybe(60) ? ['name' => $pick(['Amazon EU', 'VICTOR;FALCON;RUIZ', '*****', '  ACME  Ltd ', 'Café Ñandú', null])] : null,
        'debtor' => $maybe(40) ? ['name' => $pick(['Victor Falcon', ' ; * ; ', 'ACME;;PAYROLL', null])] : null,
        'creditor_account' => $maybe(30) ? $withoutNulls(['iban' => $maybe(70) ? 'ES91 2100 0418 4502 0005 1332' : null, 'other' => $maybe(30) ? ['identification' => '4871'] : null]) : null,
        'debtor_account' => $maybe(30) ? $withoutNulls(['iban' => $maybe(50) ? 'DE89370400440532013000' : null, 'other' => $maybe(50) ? ['identification' => '487104XXXXXX1158'] : null]) : null,
        'bank_transaction_code' => $maybe(60) ? $pick([['code' => 'CCRD', 'sub_code' => 'POSD'], ['code' => 'MCRD', 'sub_code' => 'UPCT'], ['code' => 'PMNT'], []]) : null,
        'reference_number' => $maybe(15) ? 'RF'.mt_rand(10, 99) : null,
        'remittance_information' => $maybe(85) ? $remittance : null,
        'balance_after_transaction' => $maybe(55) ? $pick([
            ['amount' => sprintf('%d.%02d', mt_rand(0, 9000), mt_rand(0, 99)), 'currency' => 'EUR'],
            ['amount' => sprintf('%d.%02d', mt_rand(0, 9000), mt_rand(0, 99))],
            ['currency' => 'EUR'],
            [],
        ]) : null,
    ]);
};

/** A reply to a transactions request: a page of the pool, an error, a timeout, or nonsense. */
$transactionsAnswer = function (array $pool) use ($pick, $maybe): array {
    if ($maybe(14)) {
        return $pick([
            ['kind' => 'status', 'status' => 422, 'json' => ['message' => 'Wrong transactions period requested']],
            ['kind' => 'status', 'status' => 422, 'json' => ['message' => 'Wrong transactions period requested']],
            ['kind' => 'status', 'status' => 400, 'json' => ['code' => 400, 'message' => 'Error interacting with ASPSP', 'error' => 'ASPSP_ERROR']],
            ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'EXPIRED_SESSION']],
            ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
            ['kind' => 'status', 'status' => 500, 'json' => ['message' => 'Internal error']],
            ['kind' => 'timeout'],
        ]);
    }
    if ($maybe(6)) {
        return $pick([
            ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
            ['kind' => 'raw', 'status' => 200, 'body' => '"text"'],
            ['kind' => 'status', 'status' => 200, 'json' => []],
            ['kind' => 'status', 'status' => 200, 'json' => ['transactions' => 'none']],
            ['kind' => 'status', 'status' => 200, 'json' => ['transactions' => ['not a transaction']]],
        ]);
    }
    $page = array_map(fn (): array => $pick($pool), range(1, $pick([0, 1, 2, 3, 4])));

    return ['kind' => 'status', 'status' => 200, 'json' => [
        'transactions' => $maybe(8) ? array_combine(array_map(fn (int $index): string => "k{$index}", array_keys($page)), $page) : $page,
        'continuation_key' => $maybe(55) ? $pick(['next-'.mt_rand(1, 9), 'next-'.mt_rand(1, 9), mt_rand(1, 9), 0, '', '0']) : null,
    ]];
};

/** A reply to a balances request. */
$balancesAnswer = function () use ($pick, $maybe, $day, $withoutNulls): array {
    if ($maybe(15)) {
        return $pick([
            ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'EXPIRED_SESSION']],
            ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
            ['kind' => 'status', 'status' => 503, 'json' => []],
            ['kind' => 'timeout'],
            ['kind' => 'status', 'status' => 200, 'json' => []],
            ['kind' => 'status', 'status' => 200, 'json' => ['balances' => []]],
        ]);
    }
    $balance = fn (): array => $withoutNulls([
        'balance_type' => $maybe(90) ? $pick(['CLBD', 'ITAV', 'ITBD', 'OPBD', 'XPCD', 'PRCD', 'FWAV']) : null,
        'balance_amount' => $maybe(97) ? $withoutNulls(['amount' => $maybe(97) ? $pick([sprintf('%d.%02d', mt_rand(0, 90000), mt_rand(0, 99)), mt_rand(1, 9000) / 10, '-12.50']) : null, 'currency' => 'EUR']) : null,
        'reference_date' => $maybe(80) ? $day(-10, 30) : null,
    ]);

    return ['kind' => 'status', 'status' => 200, 'json' => ['balances' => array_map(fn (): array => $balance(), range(1, $pick([1, 1, 2, 3])))]];
};

/** How a step failed, by the kind the sync job tells apart. */
$failure = fn (Throwable $error): string => match (true) {
    $error instanceof WrongTransactionsPeriodException => 'wrong_period',
    $error instanceof TransientBankingProviderException => 'transient',
    $error instanceof ExpiredBankingSessionException => 'expired',
    $error instanceof InaccessibleBankAccountException => 'inaccessible',
    $error instanceof RequestException => 'request:'.$error->response->status(),
    default => 'error',
};

/** The account's rows the steps read and write. */
$effects = function (Account $account): array {
    $movements = DB::table('transactions')->where('account_id', $account->id)->get()->map(fn (object $row): array => [
        'id' => $row->id,
        'external_transaction_id' => $row->external_transaction_id,
        'dedup_fingerprint' => $row->dedup_fingerprint,
        'description' => $row->description,
        'original_description' => $row->original_description,
        'transaction_date' => $row->transaction_date,
        'amount' => (int) $row->amount,
        'currency_code' => $row->currency_code,
        'source' => $row->source,
        'creditor_name' => $row->creditor_name,
        'debtor_name' => $row->debtor_name,
        'raw_data' => json_decode($row->raw_data ?? 'null'),
        'in_space' => $row->space_id === $account->space_id,
        'deleted' => $row->deleted_at !== null,
    ])->all();
    $balances = DB::table('account_balances')->where('account_id', $account->id)->orderBy('balance_date')->get()
        ->map(fn (object $row): array => [$row->balance_date, (int) $row->balance, (bool) $row->derived])->all();

    return [
        'transactions' => $movements,
        'balances' => $balances,
        'paginate_before' => DB::table('accounts')->where('id', $account->id)->value('transactions_paginate_before'),
    ];
};

$banks = [['BBVA', 'ES'], ['N26', 'DE'], ['N26', 'ES'], ['Bankinter', 'PT'], ['Bankinter', 'ES'], ['ING', 'ES'], [null, 'FR']];
$groups = [
    ['users' => 150, 'ops' => ['transactions', 'transactions', 'transactions', 'balances', 'historical']],
    // The walk, over balances and movements of every author.
    ['users' => 50, 'ops' => ['historical', 'historical', 'balances', 'transactions']],
];
$fixture = ['groups' => []];
$scenarioNumber = 0;
foreach ($groups as $group) {
    $scenarios = [];

    for ($index = 0; $index < $group['users']; $index++) {
        $scenarioNumber++;
        DB::beginTransaction();
        DB::table('banks')->delete();
        $user = User::factory()->onboarded()->create(['currency_code' => $pick(['EUR', 'USD'])]);
        $spaceId = $user->activeSpace()->id;
        [$bankName, $country] = $pick($banks);
        $bank = $bankName === null ? null : Bank::factory()->create(['name' => $bankName, 'user_id' => $user->id]);
        $connection = BankingConnection::factory()->create(['user_id' => $user->id, 'space_id' => $spaceId, 'aspsp_name' => $bankName ?? 'Some Bank', 'aspsp_country' => $country]);
        $account = Account::factory()->create([
            'user_id' => $user->id,
            'space_id' => $spaceId,
            'bank_id' => $bank?->id,
            'banking_connection_id' => $maybe(95) ? $connection->id : null,
            'external_account_id' => $maybe(93) ? "ext-{$scenarioNumber}" : $pick([null, '', '0']),
            'currency_code' => $pick(['EUR', 'EUR', 'USD', 'JPY', 'KWD']),
            'transactions_paginate_before' => $maybe(15) ? $day(1, 20) : null,
        ]);

        $pool = array_map(fn (int $number): array => $transaction($scenarioNumber * 100 + $number), range(1, mt_rand(3, 9)));
        $transactionIds = [];
        $fingerprints = [];
        foreach (range(1, $pick([0, 1, 2, 4, 6])) as $count) {
            $known = $pick($pool);
            $source = $pick([TransactionSource::EnableBanking, TransactionSource::EnableBanking, TransactionSource::Imported, TransactionSource::ManuallyCreated]);
            $fingerprint = $source === TransactionSource::EnableBanking && $maybe(60) ? TransactionFingerprint::for($known, $bankName, $country) : null;
            // A fingerprint is unique per account.
            $fingerprint = in_array($fingerprint, $fingerprints, true) ? null : $fingerprint;
            $fingerprints[] = $fingerprint;
            $transactionIds[] = Transaction::factory()->create([
                'user_id' => $user->id,
                'space_id' => $spaceId,
                'account_id' => $account->id,
                'category_id' => null,
                'source' => $source,
                'transaction_date' => $day(-25, 30),
                'source_date' => $maybe(10) ? $day(-25, 30) : null,
                'amount' => mt_rand(-50000, 50000),
                // A row the bank sent before, keyed as the sync keys it, or only on an upper-cased id.
                'dedup_fingerprint' => $fingerprint,
                'external_transaction_id' => $source === TransactionSource::EnableBanking && $maybe(50) ? $pick([strtoupper((string) ($known['transaction_id'] ?? 'nope')), 'legacy-'.mt_rand(1, 9)]) : null,
                'deleted_at' => $maybe(15) ? now()->subDay() : null,
            ])->id;
        }
        $balanceIds = [];
        foreach (array_unique(array_map(fn (): string => $day(-25, 30), range(1, $pick([0, 1, 2, 3, 5])))) as $date) {
            $balanceIds[] = AccountBalance::factory()->create([
                'account_id' => $account->id,
                'balance_date' => $date,
                'balance' => mt_rand(-100000, 900000),
                'derived' => $maybe(40),
            ])->id;
        }

        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'id', [$spaceId]),
            $insert('space_user', 'user_id', [$user->id]),
            $insert('banks', 'id', array_values(array_filter([$bank?->id]))),
            $insert('banking_connections', 'id', [$connection->id]),
            $insert('accounts', 'id', [$account->id]),
            $insert('transactions', 'id', $transactionIds),
            $insert('account_balances', 'id', $balanceIds),
        ]));

        $steps = [];
        $previous = null;
        foreach (range(1, mt_rand(2, 5)) as $count) {
            $sent = [];
            $eventsBefore = Event::dispatched(TransactionCreated::class)->count();
            $op = $pick($group['ops']);
            $account->refresh();
            $call = match ($op) {
                'transactions' => [
                    'date_from' => $pick(['2026-11-01', '2026-11-20', '2026-11-27', '2026-08-25', '2025-11-30']),
                    'date_to' => $pick(['2026-11-30', '2026-11-30', '2026-12-01']),
                    'strategy' => $maybe(25) ? 'longest' : null,
                    'save_daily_balances' => $maybe(75),
                    'page_budget' => $maybe(60) ? null : $pick([1, 2, 3]),
                ],
                default => [],
            };
            $answers = $planned = match ($op) {
                'transactions' => array_map(fn (): array => $transactionsAnswer($pool), range(1, $pick([1, 2, 3, 4, 6]))),
                'balances' => [$balancesAnswer()],
                default => [],
            };

            try {
                $result = match ($op) {
                    'transactions' => $transactionSync->sync($account, $call['date_from'], $call['date_to'], $call['strategy'], $call['save_daily_balances'], $call['page_budget'] ?? PHP_INT_MAX),
                    'balances' => $balanceSync->sync($account),
                    'historical' => $balanceSync->calculateHistoricalBalances($account),
                };
                $outcome = ['returned' => $result];
            } catch (Throwable $error) {
                $outcome = ['failed' => $failure($error)];
            }

            $steps[] = [
                'op' => $op,
                'call' => $call,
                'answers' => $planned,
                'outcome' => $outcome,
                'sent' => $sent,
                'events' => Event::dispatched(TransactionCreated::class)->count() - $eventsBefore,
                // Only when the step changed them, to keep the fixture small: null is "as before".
                'effects' => ($now = $effects($account)) === $previous ? null : ($previous = $now),
            ];
        }

        $scenarios[] = ['account' => $account->id, 'user' => $user->id, 'known' => $transactionIds, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }

    $fixture['groups'][] = ['scenarios' => $scenarios];
}

unlink(base_path($keyPath));
echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

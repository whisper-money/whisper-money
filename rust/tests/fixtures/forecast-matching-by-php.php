<?php

/*
 * What PHP's forecast matcher and snapshots make of random users, for `forecast_matching_parity.rs`.
 * On top of each scenario of `forecast-scenarios.php` it adds lines the bank's payments would pay:
 * named lines with the rule the app writes for a typed line, lines confirmed from detected charges
 * (one fingerprint, or several in an `or` that takes several payments), lines without a rule,
 * transfers between two accounts; narrow and wide date windows and amount tolerances. Then the
 * payments, around each occurrence: early, late, across the month edge, off by a little or a lot,
 * described the way the bank writes them or not, some on the line's destination account, some zero,
 * some deleted, some already paired by the user. Then a random sequence of what the app does with
 * them: match one (the listener), match a batch of the unmatched (the import job), unmatch one
 * (a deletion), or edit one (its amount, date, account or description) and match it again. Each
 * step's result and the table at the end are recorded, with the snapshot frozen for each month the
 * scenario looks at and for the owner's month in progress. Regenerate from the repository root,
 * against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/forecast-matching-by-php.php \
 *         > rust/tests/fixtures/forecast-matching-by-php.json
 */

use App\Enums\ForecastFrequency;
use App\Enums\ForecastMatchedBy;
use App\Models\Account;
use App\Models\ForecastItem;
use App\Models\ForecastItemVersion;
use App\Models\ForecastMatch;
use App\Models\Transaction;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\ForecastMatcher;
use App\Services\Forecast\ForecastMatchRules;
use App\Services\Forecast\ForecastSnapshotService;
use Carbon\CarbonImmutable;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261217);

$payees = ['Alquiler piso', 'Netflix', 'Iberdrola', 'Nomina ACME', 'Gimnasio', 'Seguro coche', 'Colegio'];
$noise = fn (): string => $pick(['', ' REF '.mt_rand(1000, 9999), ' '.mt_rand(1, 28).'/'.mt_rand(1, 12), ' RECIBO']);

/** The rows of the matches table as the comparison reads them: no ids or timestamps. */
$table = fn (string $userId): array => ForecastMatch::query()
    ->whereIn('forecast_item_id', ForecastItem::withTrashed()->where('user_id', $userId)->select('id'))
    ->orderBy('transaction_id')
    ->get()
    ->map(fn (ForecastMatch $match): array => [
        'item' => $match->forecast_item_id,
        'occurrence' => $match->occurrence_date->toDateString(),
        'transaction' => $match->transaction_id,
        'by' => $match->matched_by->value,
        'deviation' => $match->deviation,
    ])
    ->all();
$shape = fn (?ForecastMatch $match): ?array => $match === null ? null : [
    'item' => $match->forecast_item_id,
    'occurrence' => $match->occurrence_date->toDateString(),
    'by' => $match->matched_by->value,
    'deviation' => $match->deviation,
];

$scenarios = [];
for ($index = 0; $index < 16; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts, 'accountIds' => $accountIds, 'sql' => $sql] = $seedScenario();
    $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
    $accounts = Account::query()->whereIn('id', $accountIds)->get()->all();

    $created = [];
    $itemIds = [];
    foreach (range(1, mt_rand(2, 6)) as $count) {
        $account = $pick($accounts);
        $payee = $pick($payees);
        $frequency = $pick([ForecastFrequency::Monthly, ForecastFrequency::Monthly, ForecastFrequency::Weekly, ForecastFrequency::Quarterly, ForecastFrequency::Once]);
        $amount = ($maybe(80) ? -1 : 1) * ($maybe(20) ? mt_rand(1, 40) : mt_rand(5, 2000)) * 100;
        $destination = $maybe(20) ? collect($accounts)->first(fn (Account $other): bool => $other->id !== $account->id) : null;
        $words = explode(' ', mb_strtolower($payee));
        $rules = match (mt_rand(1, 5)) {
            1 => null,
            2 => ForecastMatchRules::forName($payee),
            3 => ForecastMatchRules::forFingerprints([['fingerprint' => implode(' ', $words), 'field' => 'description']]),
            4 => ForecastMatchRules::forFingerprints([['fingerprint' => $words[0], 'field' => 'description'], ['fingerprint' => mb_strtolower($pick($payees)), 'field' => 'creditor_name']]),
            default => $maybe(50) ? [] : ForecastMatchRules::forName($payee),
        };
        $anchor = $day($starts[0], 40);
        $item = ForecastItem::factory()->frequency($frequency)->create([
            ...$owned,
            'account_id' => $account->id,
            'destination_account_id' => $destination?->id,
            'name' => $payee,
            'anchor_date' => $anchor,
            'ends_on' => $maybe(15) ? $day($anchor, 60) : null,
            'match_rules_json' => $rules,
            'date_window_days' => $pick([0, 1, 3, 3, 5, 7]),
            'amount_tolerance' => $pick([0, 100, 500, 2000, 10000]),
            'archived_at' => $maybe(8) ? now() : null,
            'deleted_at' => $maybe(5) ? now() : null,
        ]);
        ForecastItemVersion::query()->where('forecast_item_id', $item->id)->delete();
        ForecastItemVersion::query()->create(['forecast_item_id' => $item->id, 'effective_from' => $anchor, 'amount' => $amount]);
        $itemIds[] = $item->id;
        // A twin on the same schedule leaves its payments to the user: two occurrences fit as well.
        if ($maybe(15)) {
            $twin = $item->replicate();
            $twin->save();
            ForecastItemVersion::query()->create(['forecast_item_id' => $twin->id, 'effective_from' => $anchor, 'amount' => $maybe(50) ? $amount : $amount + 100]);
            $itemIds[] = $twin->id;
        }

        // Payments around the occurrences of the next months.
        foreach (range(0, $frequency === ForecastFrequency::Once ? 0 : mt_rand(1, 5)) as $nth) {
            $scheduled = $frequency === ForecastFrequency::Once ? $anchor : (string) $frequency->occurrence($anchor, $nth);
            foreach (range(1, $maybe(20) ? 2 : 1) as $copy) {
                $onDestination = $destination !== null && $maybe(40);
                $paid = ($maybe(70) ? $amount : $amount + mt_rand(-3000, 3000)) * ($onDestination ? -1 : 1);
                $created[] = Transaction::withoutEvents(fn () => Transaction::factory()->create([
                    ...$owned,
                    'account_id' => $onDestination ? $destination->id : $account->id,
                    'category_id' => null,
                    'description' => $maybe(75) ? strtoupper($payee).$noise() : 'COMPRA '.mt_rand(100, 999),
                    'creditor_name' => $maybe(30) ? $pick($payees) : null,
                    'transaction_date' => ForecastCalendar::addDays($scheduled, $pick([0, 0, 0, 1, -1, 2, -3, 4, -6, 9])),
                    'amount' => $maybe(8) ? 0 : $paid,
                    'currency_code' => $account->currency_code,
                    'notes' => null,
                    'deleted_at' => $maybe(4) ? now() : null,
                ]))->id;
            }
        }
    }
    // Some payments the user paired themselves, to a line or not of their account.
    foreach (collect($created)->shuffle()->take(mt_rand(0, 3)) as $paired) {
        if (ForecastMatch::query()->where('transaction_id', $paired)->doesntExist()) {
            $transaction = Transaction::withTrashed()->find($paired);
            ForecastMatch::query()->create(['forecast_item_id' => $pick($itemIds), 'transaction_id' => $paired, 'occurrence_date' => $transaction->transaction_date->toDateString(), 'matched_by' => ForecastMatchedBy::User, 'deviation' => mt_rand(-500, 500)]);
        }
    }
    $sql = [
        ...$sql,
        ...array_values(array_filter([
            $insert('forecast_items', 'id', $itemIds),
            $insert('forecast_item_versions', 'forecast_item_id', $itemIds),
            $insert('transactions', 'id', $created),
            $insert('forecast_matches', 'transaction_id', $created),
        ])),
    ];

    // What the app does with the payments, in a random order.
    // Mostly the payments, with some of the history.
    $history = Transaction::withTrashed()->where('user_id', $user->id)->whereNotIn('id', $created)->pluck('id')->shuffle()->take(8)->all();
    $candidates = collect([...$created, ...$created, ...$history])->shuffle()->all();
    $steps = [];
    foreach (array_slice($candidates, 0, 40) as $transactionId) {
        $roll = mt_rand(1, 100);
        if ($roll <= 60) {
            $transaction = Transaction::withTrashed()->find($transactionId);
            $steps[] = ['op' => 'match', 'id' => $transactionId, 'result' => $shape(app(ForecastMatcher::class)->match($transaction))];
        } elseif ($roll <= 72) {
            $batch = collect($candidates)->shuffle()->take(mt_rand(2, 8))->values()->all();
            $count = app(ForecastMatcher::class)->matchUnmatched(Transaction::query()->whereIn('id', $batch)->orderBy('id')->get());
            $steps[] = ['op' => 'batch', 'ids' => $batch, 'result' => $count];
        } elseif ($roll <= 78) {
            app(ForecastMatcher::class)->unmatch($transactionId);
            $steps[] = ['op' => 'unmatch', 'id' => $transactionId, 'result' => null];
        } else {
            $transaction = Transaction::withTrashed()->find($transactionId);
            $changes = match (mt_rand(1, 4)) {
                1 => ['amount' => $transaction->amount + mt_rand(-5000, 5000)],
                2 => ['transaction_date' => ForecastCalendar::addDays($transaction->transaction_date->toDateString(), mt_rand(-8, 8))],
                3 => ['account_id' => $pick($accountIds)],
                default => ['description' => $maybe(50) ? 'BIZUM '.mt_rand() : strtoupper($pick($payees))],
            };
            Transaction::withoutEvents(fn () => $transaction->update($changes));
            $steps[] = ['op' => 'edit', 'id' => $transactionId, 'changes' => $changes, 'result' => $shape(app(ForecastMatcher::class)->match($transaction->fresh() ?? Transaction::withTrashed()->find($transactionId)))];
        }
    }

    // The months the scenario looks at, and the owner's month in progress at a random hour.
    $snapshots = [];
    foreach (array_unique(array_map(fn (string $start): string => ForecastCalendar::monthStart($start), $starts)) as $month) {
        $snapshots[] = ['month' => $month, 'payload' => app(ForecastSnapshotService::class)->freeze($user, $spaceId, $month)->payload];
    }
    $now = CarbonImmutable::parse($pick($starts).' '.mt_rand(0, 23).':'.mt_rand(10, 59).':00', $user->timezone)->utc();
    Carbon::setTestNow($now);
    $current = app(ForecastSnapshotService::class)->freezeCurrentMonth($user->fresh())
        ->map(fn ($snapshot): array => ['space' => $snapshot->space_id, 'month' => $snapshot->month->toDateString(), 'payload' => $snapshot->payload])
        ->sortBy('space')->values()->all();

    $scenarios[] = [
        'user' => $user->id,
        'space' => $spaceId,
        'sql' => $sql,
        'steps' => $steps,
        'matches' => $table($user->id),
        'snapshots' => $snapshots,
        'now' => $now->toIso8601ZuluString(),
        'current' => $current,
    ];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

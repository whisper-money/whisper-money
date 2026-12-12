<?php

/*
 * What PHP's forecast writers leave in the tables, for `forecast_writers_parity.rs`. On top of each
 * scenario of `forecast-scenarios.php` it adds lines whose last payments drifted, dismissals,
 * snapshots, a review completion, alerts and their bell rows. Then a random sequence of what the
 * app does at a random time (month edges and leap days included, Pro or free, in the user's
 * timezone): add a typed line (`ForecastItemWriter::create`), change one occurrence or this one and
 * the following (`changeOccurrence`, `changeFromHere`, rescheduling included), archive a line,
 * confirm suggestions (`ForecastLineWriter::fromCandidates`), type a yearly or one-off charge
 * (`manual`), look for the drift suggestion of a line and accept it, read the edit window, start
 * over (`FORECAST_WRITERS=edits` leaves out the review's: confirming, typing in, starting over). Each step's result and the user's forecast tables at the end are recorded, ids of the lines
 * the steps created labelled by order. Regenerate from the repository root, against a migrated
 * scratch database:
 *
 *     DB_DATABASE=<scratch> [FORECAST_WRITERS=edits] php rust/tests/fixtures/forecast-writers-by-php.php \
 *         > rust/tests/fixtures/forecast-writers-by-php.json
 */

use App\Enums\ForecastConfidence;
use App\Enums\ForecastFrequency;
use App\Enums\ForecastItemSource;
use App\Enums\ForecastMatchedBy;
use App\Enums\ForecastSuggestionKind;
use App\Models\Account;
use App\Models\ForecastAlert;
use App\Models\ForecastDismissal;
use App\Models\ForecastItem;
use App\Models\ForecastItemVersion;
use App\Models\ForecastMatch;
use App\Models\ForecastReviewCompletion;
use App\Models\ForecastSnapshot;
use App\Models\Space;
use App\Models\Transaction;
use App\Notifications\ForecastAlertRaised;
use App\Services\Forecast\Data\ForecastCandidate;
use App\Services\Forecast\Data\NewForecastLine;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\ForecastDrift;
use App\Services\Forecast\ForecastEditWindow;
use App\Services\Forecast\ForecastItemWriter;
use App\Services\Forecast\ForecastLineWriter;
use App\Services\Forecast\ForecastMatchRules;
use App\Services\Forecast\ForecastStartOver;
use Carbon\CarbonImmutable;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Schema;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261218);
// `FORECAST_WRITERS=edits` leaves out what the review does: confirmed and typed lines, start over.
$withReview = getenv('FORECAST_WRITERS') !== 'edits';
config(['subscriptions.enabled' => true]);

$payees = ['Alquiler piso', 'Netflix', 'Iberdrola', 'Nomina ACME', 'Gimnasio', 'Seguro coche', 'Colegio', '  Cafe  ', ''];
$tables = [
    'forecast_items' => "user_id = '{u}'",
    'forecast_item_versions' => "forecast_item_id IN (SELECT id FROM forecast_items WHERE user_id = '{u}')",
    'forecast_item_overrides' => "forecast_item_id IN (SELECT id FROM forecast_items WHERE user_id = '{u}')",
    'forecast_matches' => "forecast_item_id IN (SELECT id FROM forecast_items WHERE user_id = '{u}')",
    'forecast_dismissals' => "user_id = '{u}'",
    'forecast_estimate_adjustments' => "user_id = '{u}'",
    'forecast_snapshots' => "user_id = '{u}'",
    'forecast_alerts' => "user_id = '{u}'",
    'forecast_review_completions' => "user_id = '{u}'",
    'forecast_excluded_transactions' => "transaction_id IN (SELECT id FROM transactions WHERE user_id = '{u}')",
    'forecast_account_settings' => "account_id IN (SELECT id FROM accounts WHERE user_id = '{u}')",
    'notifications' => "notifiable_id = '{u}'",
];

$tables = $withReview ? $tables : array_slice($tables, 0, 4);

/** One SQL per table: its rows as a JSON array, without ids or timestamps of their own. */
$dumps = function (string $userId) use ($tables): array {
    $queries = [];
    foreach ($tables as $table => $where) {
        $columns = DB::table('information_schema.columns')->where('table_schema', DB::getDatabaseName())->where('table_name', $table)
            ->whereNotIn('column_name', ['id', 'created_at', 'updated_at'])->orderBy('ordinal_position')->pluck('COLUMN_NAME')->all();
        $pairs = implode(', ', array_map(fn (string $column): string => "'{$column}', `{$column}`", $columns));
        $queries[$table] = "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT({$pairs})), JSON_ARRAY()) AS CHAR) FROM `{$table}` WHERE ".str_replace('{u}', $userId, $where);
    }

    return $queries;
};

$scenarios = [];
for ($index = 0; $index < 60; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts, 'accountIds' => $accountIds, 'sql' => $sql] = $seedScenario();
    $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
    $otherSpaceId = Space::query()->where('owner_id', $user->id)->where('id', '!=', $spaceId)->value('id');
    $accounts = Account::query()->whereIn('id', $accountIds)->whereNull('deleted_at')->get();
    $moving = $accounts->all();

    $isPro = $maybe(50);
    if ($isPro) {
        $user->subscriptions()->create(['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_status' => 'active', 'stripe_price' => 'price_factory']);
    }

    // Lines whose last payments strayed from them, some by a little, some in both directions.
    $created = [];
    $drifting = [];
    foreach (range(1, $maybe(70) ? mt_rand(1, 3) : 0) as $count) {
        $account = $pick($moving);
        $amount = -mt_rand(10, 100) * 100;
        $anchor = ForecastCalendar::monthStart($starts[0], -mt_rand(3, 8));
        $item = ForecastItem::factory()->frequency(ForecastFrequency::Monthly)->create([
            ...$owned, 'account_id' => $account->id, 'destination_account_id' => null, 'destination_external' => false,
            'name' => $pick($payees), 'anchor_date' => $anchor, 'ends_on' => null, 'archived_at' => null, 'deleted_at' => null,
            'amount_tolerance' => $pick([0, 50, 500]),
        ]);
        ForecastItemVersion::query()->where('forecast_item_id', $item->id)->delete();
        ForecastItemVersion::query()->create(['forecast_item_id' => $item->id, 'effective_from' => $anchor, 'amount' => $amount]);
        $factor = $pick([1.5, 1.5, 0.5, 1.02, 3]);
        foreach (range(0, mt_rand(1, 4)) as $nth) {
            $date = (string) ForecastFrequency::Monthly->occurrence($anchor, $nth);
            $paid = (int) round($amount * ($maybe(15) ? 1 / $factor : $factor));
            $transaction = Transaction::withoutEvents(fn () => Transaction::factory()->create([
                ...$owned, 'account_id' => $maybe(90) ? $account->id : $pick($moving)->id, 'category_id' => null, 'transaction_date' => $date,
                'amount' => $paid, 'currency_code' => $account->currency_code, 'notes' => null, 'deleted_at' => $maybe(5) ? now() : null,
            ]));
            ForecastMatch::query()->create(['forecast_item_id' => $item->id, 'transaction_id' => $transaction->id, 'occurrence_date' => $date, 'matched_by' => ForecastMatchedBy::Auto, 'deviation' => $paid - $amount]);
            $created[] = $transaction->id;
        }
        $created[] = $item->id;
        $drifting[] = $item->id;
    }

    // What start-over clears besides the lines.
    foreach (range(1, mt_rand(0, 2)) as $count) {
        ForecastDismissal::query()->create(['user_id' => $user->id, 'space_id' => $pick([$spaceId, $otherSpaceId]), 'fingerprint' => 'fp'.mt_rand(), 'kind' => $pick(['recurring', 'annual', 'spike'])]);
    }
    if ($maybe(50)) {
        ForecastReviewCompletion::query()->create(['user_id' => $user->id, 'space_id' => $pick([$spaceId, $otherSpaceId]), 'completed_at' => now()]);
    }
    if ($maybe(50)) {
        ForecastSnapshot::query()->create(['user_id' => $user->id, 'space_id' => $pick([$spaceId, $otherSpaceId]), 'month' => ForecastCalendar::monthStart($starts[0]), 'payload' => ['seed' => mt_rand()], 'frozen_at' => now()]);
    }
    $alerts = [];
    foreach (range(1, mt_rand(0, 3)) as $count) {
        $alerts[] = ForecastAlert::factory()->create(['user_id' => $user->id, 'space_id' => $pick([$spaceId, $otherSpaceId]), 'account_id' => $pick($moving)->id, 'month' => ForecastCalendar::monthStart($starts[0], $count)]);
    }
    foreach (range(1, mt_rand(0, 3)) as $count) {
        $named = $alerts === [] || $maybe(30) ? [] : collect($alerts)->shuffle(mt_rand())->take(mt_rand(1, 2))->pluck('id')->all();
        $user->notifications()->create(['id' => (string) Str::uuid7(), 'type' => $maybe(85) ? ForecastAlertRaised::class : 'App\Notifications\Other', 'data' => ['alerts' => $named, 'n' => mt_rand()], 'read_at' => $maybe(30) ? now() : null]);
    }
    $sql = [
        ...$sql,
        ...array_values(array_filter([
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('forecast_items', 'id', array_values(array_filter($created, fn (string $id): bool => ForecastItem::query()->whereKey($id)->exists()))),
            $insert('forecast_item_versions', 'forecast_item_id', $drifting),
            $insert('transactions', 'id', array_values(array_filter($created, fn (string $id): bool => Transaction::withTrashed()->whereKey($id)->exists()))),
            $insert('forecast_matches', 'transaction_id', $created),
            $insert('forecast_dismissals', 'user_id', [$user->id]),
            $insert('forecast_review_completions', 'user_id', [$user->id]),
            $insert('forecast_snapshots', 'user_id', [$user->id]),
            $insert('forecast_alerts', 'user_id', [$user->id]),
            $insert('notifications', 'notifiable_id', [$user->id]),
        ])),
    ];

    $labels = [];
    $label = function (string $id) use (&$labels): string {
        return $labels[$id] ?? $id;
    };
    $register = function (ForecastItem $item) use (&$labels): string {
        $labels[$item->id] ??= 'new'.count($labels);

        return $labels[$item->id];
    };
    $liveItems = fn () => ForecastItem::query()->where('user_id', $user->id)->whereNull('archived_at')->orderBy('id')->get();
    $randomDay = fn (string $near, int $spread): string => ForecastCalendar::addDays($near, mt_rand(-$spread, $spread));
    $edges = ['2027-01-31', '2027-02-28', '2028-02-29', '2027-03-01', '2027-12-31', '2027-04-30', '2028-01-01', ...$starts];
    $now = null;
    $dumpSql = $dumps($user->id);

    $steps = [];
    foreach (range(1, mt_rand(8, 18)) as $number) {
        if ($now === null || $maybe(30)) {
            $day = $pick($edges);
            $now = CarbonImmutable::parse($day.' '.mt_rand(0, 23).':'.mt_rand(10, 59).':00', $user->timezone)->utc();
        }
        Carbon::setTestNow($now);
        $fresh = $user->fresh();
        $today = $fresh->localToday()->toDateString();
        $items = $liveItems();
        $step = ['now' => $now->toIso8601ZuluString()];
        $roll = mt_rand(1, 100);
        if (! $withReview && ($roll > 97 || ($roll > 64 && $roll <= 82))) {
            $roll = mt_rand(1, 64);
        }

        try {
            if ($roll <= 18 || $items->isEmpty()) {
                $account = $pick($moving);
                $destination = $maybe(20) ? $pick($moving) : null;
                $frequency = $pick(ForecastFrequency::cases());
                $amount = ($maybe(80) ? -1 : 1) * mt_rand(1, 3000) * $pick([1, 7, 100]);
                $name = $pick($payees);
                $line = [
                    'account' => $account->id, 'name' => $name, 'amount' => $amount, 'frequency' => $frequency->value,
                    'anchor' => $randomDay($today, 60), 'endsOn' => $maybe(20) ? $randomDay($today, 200) : null,
                    'category' => $maybe(30) ? \Illuminate\Support\Facades\DB::table('categories')->where('user_id', $user->id)->orderBy('id')->pluck('id')->whenEmpty(fn ($ids) => $ids->push(null))->pipe(fn ($ids) => $ids->values()[mt_rand(0, $ids->count() - 1)]) : null,
                    'destination' => $destination?->id, 'external' => $maybe(15), 'source' => $pick(ForecastItemSource::cases())->value,
                    'fingerprint' => $maybe(30) ? 'fp'.mt_rand(1, 99) : null, 'tolerance' => $maybe(40) ? mt_rand(0, 5000) : null,
                    'rules' => $maybe(20) ? ForecastMatchRules::forName($pick($payees)) : null,
                ];
                $created = app(ForecastItemWriter::class)->create($fresh, $spaceId, new NewForecastLine(
                    $line['account'], $line['name'], $line['amount'], $frequency, $line['anchor'], $line['endsOn'], $line['category'],
                    $line['destination'], $line['external'], ForecastItemSource::from($line['source']), $line['fingerprint'], $line['tolerance'], $line['rules'],
                ));
                $step += ['op' => 'create', 'line' => $line, 'result' => $register($created)];
            } elseif ($roll <= 34) {
                $item = $items->values()[mt_rand(0, $items->count() - 1)];
                $date = $maybe(70) ? (string) ($item->frequency === ForecastFrequency::Once ? $item->anchor_date->toDateString() : $item->frequency->occurrence($item->anchor_date->toDateString(), mt_rand(0, 8))) : $randomDay($today, 40);
                $amount = $maybe(60) ? -mt_rand(1, 900) * 100 : null;
                $movedTo = $maybe(50) ? ($maybe(20) ? $date : $randomDay($date, 20)) : null;
                app(ForecastItemWriter::class)->changeOccurrence($item, $date, $amount, $movedTo);
                $step += ['op' => 'changeOccurrence', 'item' => $label($item->id), 'date' => $date, 'amount' => $amount, 'movedTo' => $movedTo, 'result' => null];
            } elseif ($roll <= 56) {
                $item = $items->values()[mt_rand(0, $items->count() - 1)];
                $date = $maybe(70) ? (string) ($item->frequency === ForecastFrequency::Once ? $item->anchor_date->toDateString() : $item->frequency->occurrence($item->anchor_date->toDateString(), mt_rand(0, 8))) : $randomDay($today, 90);
                $amount = $maybe(60) ? -mt_rand(1, 900) * 100 : null;
                $frequency = $maybe(35) ? $pick(ForecastFrequency::cases()) : null;
                $dayOfMonth = $maybe(35) ? mt_rand(1, 31) : null;
                $changed = app(ForecastItemWriter::class)->changeFromHere($fresh, $item, $date, $amount, $frequency, $dayOfMonth);
                $step += ['op' => 'changeFromHere', 'item' => $label($item->id), 'date' => $date, 'amount' => $amount, 'frequency' => $frequency?->value, 'day' => $dayOfMonth, 'result' => $register($changed)];
            } elseif ($roll <= 64) {
                $item = $items->values()[mt_rand(0, $items->count() - 1)];
                app(ForecastItemWriter::class)->archive($item);
                $step += ['op' => 'archive', 'item' => $label($item->id), 'result' => null];
            } elseif ($roll <= 76) {
                $account = $pick($moving);
                $samples = Transaction::withTrashed()->where('user_id', $user->id)->where('account_id', $account->id)->orderBy('id')->get()->shuffle(mt_rand())->take(mt_rand(1, 6))->sortBy('transaction_date');
                $candidates = [];
                foreach (range(1, mt_rand(1, 3)) as $each) {
                    $frequency = $pick([ForecastFrequency::Monthly, ForecastFrequency::Monthly, ForecastFrequency::Weekly, ForecastFrequency::Quarterly, ForecastFrequency::Yearly, ForecastFrequency::Once, ForecastFrequency::Bimonthly]);
                    $ids = $samples->shuffle(mt_rand())->take(mt_rand(1, 3))->sortBy('transaction_date')->pluck('id')->values()->all();
                    if ($ids === []) {
                        $ids = [Transaction::withTrashed()->where('user_id', $user->id)->value('id')];
                    }
                    $candidates[] = [
                        'kind' => $pick(ForecastSuggestionKind::cases())->value, 'account' => $account->id, 'currency' => $account->currency_code,
                        'name' => $pick($payees), 'fingerprint' => $maybe(75) ? mb_strtolower($pick(['alquiler', 'netflix', 'iberdrola', 'movement '.mt_rand(1, 9)])) : null,
                        'category' => $maybe(30) ? \Illuminate\Support\Facades\DB::table('categories')->where('user_id', $user->id)->orderBy('id')->pluck('id')->whenEmpty(fn ($ids) => $ids->push(null))->pipe(fn ($ids) => $ids->values()[mt_rand(0, $ids->count() - 1)]) : null,
                        'frequency' => $frequency->value, 'amount' => ($maybe(80) ? -1 : 1) * mt_rand(1, 2000) * 100, 'tolerance' => mt_rand(0, 4000),
                        'anchorDay' => mt_rand(1, 31), 'nextDate' => $randomDay($today, 50), 'lastChargedOn' => $randomDay($today, 90),
                        'confidence' => ForecastConfidence::High->value, 'transactions' => $ids,
                        'destination' => $maybe(15) ? $pick($moving)->id : null, 'unknown' => $maybe(15),
                    ];
                }
                $objects = array_map(fn (array $c): ForecastCandidate => new ForecastCandidate(
                    ForecastSuggestionKind::from($c['kind']), $c['account'], $c['currency'], $c['name'], $c['fingerprint'], $c['category'],
                    ForecastFrequency::from($c['frequency']), $c['amount'], $c['tolerance'], $c['anchorDay'], $c['nextDate'], $c['lastChargedOn'],
                    ForecastConfidence::from($c['confidence']), $c['transactions'], $c['destination'], $c['unknown'],
                ), $candidates);
                $made = app(ForecastLineWriter::class)->fromCandidates($fresh, $spaceId, $objects);
                $step += ['op' => 'fromCandidates', 'candidates' => $candidates, 'result' => $register($made)];
            } elseif ($roll <= 82) {
                $account = $pick($moving);
                $frequency = $pick([ForecastFrequency::Yearly, ForecastFrequency::Once]);
                $month = mt_rand(1, 12);
                $amount = -mt_rand(1, 5000) * 100;
                $name = $pick($payees);
                $made = app(ForecastLineWriter::class)->manual($fresh, $spaceId, $account->id, $name, $amount, $month, $frequency);
                $step += ['op' => 'manual', 'account' => $account->id, 'name' => $name, 'amount' => $amount, 'month' => $month, 'frequency' => $frequency->value, 'result' => $register($made)];
            } elseif ($roll <= 92) {
                $item = $drifting !== [] && $maybe(70) ? ($items->firstWhere('id', $pick($drifting)) ?? $items->values()[mt_rand(0, $items->count() - 1)]) : $items->values()[mt_rand(0, $items->count() - 1)];
                $drift = app(ForecastDrift::class);
                $ref = $label($item->id);
                $suggestion = $drift->suggestionFor($item);
                $from = $suggestion === null ? null : $drift->startsOn($fresh, $item, $suggestion);
                $shown = $suggestion?->toArray();
                if ($shown !== null) {
                    $shown['itemId'] = $label($shown['itemId']);
                }
                $accepted = null;
                if ($from !== null && app(ForecastEditWindow::class)->allowsMonth($fresh, ForecastCalendar::monthKey($from))) {
                    $accepted = $register(app(ForecastItemWriter::class)->changeFromHere($fresh, $item, $from, $suggestion->amount, null, null));
                }
                $step += ['op' => 'drift', 'item' => $ref, 'result' => ['suggestion' => $shown, 'from' => $from, 'accepted' => $accepted]];
            } elseif ($roll <= 97) {
                $window = app(ForecastEditWindow::class);
                $item = $items->values()[mt_rand(0, $items->count() - 1)];
                $month = ForecastCalendar::monthKey($randomDay($today, 90));
                $date = $randomDay($today, 90);
                $step += ['op' => 'window', 'item' => $label($item->id), 'month' => $month, 'date' => $date, 'result' => [
                    $window->firstMonth($fresh), $window->lastMonth($fresh), $window->allowsMonth($fresh, $month), $window->allowsNewDate($fresh, $date), $window->allowsOccurrence($fresh, $item, $date),
                ]];
            } else {
                app(ForecastStartOver::class)->startOver($fresh, $spaceId);
                $step += ['op' => 'startOver', 'result' => null];
            }
        } catch (Throwable $exception) {
            $step['result'] = 'error';
            $step['op'] ??= 'failed';
        }
        $steps[] = $step;
    }

    $tablesAfter = [];
    foreach ($dumpSql as $table => $query) {
        $tablesAfter[$table] = json_decode(DB::scalar($query), true, flags: JSON_THROW_ON_ERROR);
    }
    // Mapped to labels, so Rust's own ids compare.
    $mapped = json_decode(strtr(json_encode($tablesAfter), $labels), true);
    $scenarios[] = ['user' => $user->id, 'space' => $spaceId, 'isPro' => $isPro, 'sql' => $sql, 'dumps' => $dumpSql, 'steps' => $steps, 'tables' => $mapped];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

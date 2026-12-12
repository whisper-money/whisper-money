<?php

/*
 * What PHP's `forecast:refresh` makes of random users, for `forecast_alerts_parity.rs`. On top of
 * each scenario of `forecast-scenarios.php` the user gets the Forecast flag, a language, Pro or
 * not, an email preference, a suppressed address now and then, and lines that run their accounts
 * short. Then time goes by: the refresh runs at several instants (the owner's month edges, the
 * hours around their clock's changes, a Monday 06:00, days and weeks later), with what the user
 * does in between (a one-off charge or windfall, a line archived, a minimum wanted, the email
 * turned off or on, a payment booked) and now and then a "remind me later" on the dashboard's card.
 * After each run it records the stored alerts, the bell rows, the emails (subject, text and a hash
 * of the HTML), the dashboard's card, what snoozing did, the snapshots, the matches and the weekly
 * suggestion count. Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/forecast-alerts-by-php.php \
 *         > rust/tests/fixtures/forecast-alerts-by-php.json
 */

use App\Enums\ForecastFrequency;
use App\Enums\ForecastItemKind;
use App\Features\Forecast;
use App\Mail\ForecastAlertEmail;
use App\Enums\AccountType;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\ForecastAccountSetting;
use App\Models\ForecastAlert;
use App\Models\ForecastItem;
use App\Models\ForecastItemVersion;
use App\Models\ForecastMatch;
use App\Models\ForecastSnapshot;
use App\Models\SuppressedEmailAddress;
use App\Models\Transaction;
use App\Models\User;
use App\Models\UserSetting;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\ForecastDashboardAlert;
use Carbon\CarbonImmutable;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\URL;
use Laravel\Pennant\Feature;

require __DIR__.'/forecast-scenarios.php';

config(['subscriptions.enabled' => true, 'cache.default' => 'array', 'app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
mt_srand(20261218);

$stamp = fn ($value): ?string => $value?->format('Y-m-d H:i:s');

/** The stored alerts of the user as the comparison reads them: no ids, by account and month. */
$alertRows = fn (User $user): array => ForecastAlert::query()
    ->where('user_id', $user->id)
    ->get()
    ->sortBy(fn (ForecastAlert $alert): string => $alert->account_id.'|'.$alert->month->toDateString())
    ->map(fn (ForecastAlert $alert): array => [
        'key' => $alert->key(),
        'level' => $alert->level->value,
        'first_seen_at' => $stamp($alert->first_seen_at),
        'notified_at' => $stamp($alert->notified_at),
        'resolved_at' => $stamp($alert->resolved_at),
        'snoozed_until' => $alert->snoozed_until?->toDateString(),
        'lowest_balance' => $alert->lowest_balance,
        'lowest_on' => $alert->lowest_on?->toDateString(),
        'causes' => $alert->causes,
        'created_at' => $stamp($alert->created_at),
        'updated_at' => $stamp($alert->updated_at),
    ])
    ->values()
    ->all();

/** What an alert id stands for across both backends: its account and month. */
$keyOf = fn (string $id): ?string => ForecastAlert::query()->find($id)?->key();

$matchRows = fn (User $user): array => ForecastMatch::query()
    ->whereIn('forecast_item_id', ForecastItem::withTrashed()->where('user_id', $user->id)->select('id'))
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

$scenarios = [];
// The last two scenarios are scripted, to land exactly on the edges random times seldom hit: the
// day a snooze ends (on the UTC clock and on the owner's), and a problem that comes back within
// the week or after it. A rent of 300 on the 15th runs a 1.000 balance short from February 2027.
const RANDOM_SCENARIOS = 14;
for ($index = 0; $index < RANDOM_SCENARIOS + 2; $index++) {
    $scripted = $index >= RANDOM_SCENARIOS;
    DB::beginTransaction();
    Carbon::setTestNow('2026-01-01 00:00:00');
    if ($scripted) {
        $user = User::factory()->create(['currency_code' => 'EUR', 'onboarded_at' => now(), 'timezone' => $index === RANDOM_SCENARIOS ? 'UTC' : 'America/Los_Angeles']);
        $spaceId = $user->activeSpace()->id;
        $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
        $checking = Account::factory()->create([...$owned, 'type' => AccountType::Checking, 'currency_code' => 'EUR']);
        AccountBalance::factory()->create(['account_id' => $checking->id, 'balance_date' => '2026-11-01', 'balance' => 100000]);
        $accountIds = [$checking->id];
        $starts = ['2026-11-01'];
        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id]),
            $insert('spaces', 'id', [$spaceId]),
            $insert('space_user', 'space_id', [$spaceId]),
            $insert('accounts', 'id', $accountIds),
            $insert('account_balances', 'account_id', $accountIds),
        ]));
    } else {
        ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts, 'accountIds' => $accountIds, 'sql' => $sql] = $seedScenario();
    }
    $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
    $accounts = Account::query()->whereIn('id', $accountIds)->get()->all();
    $liquid = array_values(array_filter($accounts, fn (Account $account): bool => in_array($account->type->value, ['checking', 'savings'], true)));
    $liquid = $liquid === [] ? $accounts : $liquid;

    // A forecast user: the flag, a language, Pro or not, what they want to be told.
    Feature::for($user)->activate(Forecast::class);
    $user->forceFill(['locale' => $scripted ? 'en' : $pick(['en', 'es', 'fr'])])->save();
    if ($scripted || $maybe(60)) {
        $user->subscriptions()->create(['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_price' => 'price_x', 'stripe_status' => 'active']);
    }
    UserSetting::query()->updateOrCreate(['user_id' => $user->id], ['forecast_notify_email' => $scripted || ! $maybe(25)]);
    if (! $scripted && $maybe(15)) {
        SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => 'bounce', 'suppressed_at' => now()]);
    }

    // Lines that run the liquid accounts short, in a few months or many.
    $addLine = function (Account $account, int $amount, string $anchor, ForecastFrequency $frequency, string $name) use ($owned): ForecastItem {
        $item = ForecastItem::factory()->frequency($frequency)->create([
            ...$owned,
            'account_id' => $account->id,
            'name' => $name,
            'kind' => $frequency === ForecastFrequency::Once ? ForecastItemKind::OneOff : ForecastItemKind::Recurring,
            'anchor_date' => $anchor,
            'ends_on' => null,
            'archived_at' => null,
            'deleted_at' => null,
            'destination_account_id' => null,
        ]);
        ForecastItemVersion::query()->where('forecast_item_id', $item->id)->delete();
        ForecastItemVersion::query()->create(['forecast_item_id' => $item->id, 'effective_from' => $anchor, 'amount' => $amount]);

        return $item;
    };
    $extra = [];
    if ($scripted) {
        $extra[] = $addLine($liquid[0], -30000, '2026-11-15', ForecastFrequency::Monthly, 'Rent');
    }
    foreach ($scripted ? [] : collect($liquid)->shuffle()->take(mt_rand(1, 2)) as $account) {
        $frequency = $pick([ForecastFrequency::Monthly, ForecastFrequency::Monthly, ForecastFrequency::Weekly, ForecastFrequency::Yearly, ForecastFrequency::Quarterly]);
        $extra[] = $addLine($account, -mt_rand(5, 200) * 1000, $day($starts[0], 120), $frequency, $pick(['Rent', 'Insurance', 'Tuition', 'Car', 'Taxes']));
    }
    foreach ($extra as $line) {
        if (! $scripted && $maybe(40)) {
            ForecastAccountSetting::query()->updateOrCreate(['account_id' => $line->account_id], ['minimum_balance' => mt_rand(0, 200) * 1000]);
        }
    }

    // A payment booked without events, as if it arrived before its line did.
    $payments = [];
    foreach (collect($extra)->take(2) as $line) {
        if (! $scripted && $maybe(60)) {
            $payments[] = Transaction::withoutEvents(fn () => Transaction::factory()->create([
                ...$owned,
                'account_id' => $line->account_id,
                'category_id' => null,
                'description' => strtoupper($line->name),
                'creditor_name' => null,
                'transaction_date' => $day($starts[0], 20),
                'amount' => $line->versions()->first()->amount,
                'currency_code' => Account::query()->find($line->account_id)->currency_code,
                'notes' => null,
                'deleted_at' => null,
            ]))->id;
        }
    }

    $itemIds = array_map(fn (ForecastItem $line): string => $line->id, $extra);
    $sql = [
        ...$sql,
        ...array_values(array_filter([
            $insert('forecast_items', 'id', $itemIds),
            $insert('forecast_item_versions', 'forecast_item_id', $itemIds),
            $insert('forecast_account_settings', 'account_id', $accountIds),
            $insert('transactions', 'id', $payments),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('user_settings', 'user_id', [$user->id]),
            $insert('suppressed_email_addresses', 'email', [$user->email]),
            $insert('features', 'scope', ['App\\Models\\User|'.$user->id]),
        ])),
        // The rows PHP inserted first, then what was changed on them.
        'UPDATE users SET locale = '.DB::getPdo()->quote($user->fresh()->locale).' WHERE id = '.DB::getPdo()->quote($user->id),
        'DELETE FROM forecast_account_settings WHERE account_id IN ('.implode(', ', array_map(fn (string $id): string => DB::getPdo()->quote($id), $accountIds)).') AND id NOT IN (SELECT id FROM (SELECT id FROM forecast_account_settings) AS kept)',
    ];
    // The settings were inserted twice (the scenario's, then the lines'): keep one statement each.
    $sql = array_values(array_filter($sql, fn (string $statement): bool => ! str_starts_with($statement, 'DELETE FROM forecast_account_settings')));
    $sql = array_values(array_filter($sql, fn (string $statement): bool => ! str_starts_with($statement, 'INSERT INTO `forecast_account_settings`')));
    $sql[] = $insert('forecast_account_settings', 'account_id', $accountIds);
    $sql = array_values(array_filter($sql));
    // The scenario's own `users` insert predates the language: it is set again by the UPDATE.

    // When the refresh runs: the owner's month edges and clock changes, a Monday 06:00, then later.
    $timezone = $user->timezone;
    $local = fn (string $when): CarbonImmutable => CarbonImmutable::parse($when, $timezone)->utc();
    $first = $local($starts[0].' 00:00');
    $nextMonth = ForecastCalendar::monthStart($starts[0], 1);
    $instants = [
        $first->addHours(mt_rand(1, 20))->addMinutes(mt_rand(0, 59)),
        $local($nextMonth.' 00:00')->subMinutes(mt_rand(1, 50)),
        $local($nextMonth.' 00:00')->addMinutes(mt_rand(1, 50)),
        $local(ForecastCalendar::addDays($starts[0], mt_rand(8, 40)).' 06:'.sprintf('%02d', mt_rand(0, 59))),
        $first->addDays(mt_rand(41, 90))->addMinutes(mt_rand(0, 600)),
        $first->addDays(mt_rand(91, 200)),
    ];
    // Monday 06:00 on the owner's clock, for the weekly step.
    $monday = $first->addDays(mt_rand(1, 60));
    while ($monday->setTimezone($timezone)->dayOfWeek !== 1) {
        $monday = $monday->addDay();
    }
    $instants[] = $monday->setTimezone($timezone)->setTime(6, mt_rand(0, 59))->utc();
    // The hours around a clock change, when the owner's zone has one.
    $transitions = (new DateTimeZone($timezone))->getTransitions($first->getTimestamp(), $first->addDays(300)->getTimestamp());
    if (isset($transitions[1])) {
        $change = CarbonImmutable::createFromTimestampUTC($transitions[1]['ts']);
        array_push($instants, $change->subMinutes(mt_rand(10, 90)), $change->addMinutes(mt_rand(10, 90)));
    }
    // The database server's clock (CET here) has no 02:00 to 03:00 on the night the clocks go
    // forward, and a TIMESTAMP column refuses such a wall time: move those instants an hour on.
    $instants = array_map(function (CarbonImmutable $at): CarbonImmutable {
        $wall = $at->format('Y-m-d H:i:s');

        return CarbonImmutable::parse($wall, 'Europe/Berlin')->format('Y-m-d H:i:s') === $wall ? $at : $at->addHour();
    }, $instants);
    // A few days apart, so what goes away comes back within the week and after it.
    $series = $first->addDays(mt_rand(10, 40))->addMinutes(mt_rand(0, 600));
    foreach (range(0, 5) as $step) {
        $instants[] = $series->addDays($step * mt_rand(1, 4));
    }
    usort($instants, fn (CarbonImmutable $a, CarbonImmutable $b): int => $a <=> $b);

    $runs = [];
    $bellSeen = [];
    // The script: what happens at each instant (`ops` as SQL, and `snooze` the month put off).
    $script = [];
    if ($scripted) {
        $archive = 'UPDATE forecast_items SET archived_at = %s WHERE user_id = '.DB::getPdo()->quote($user->id);
        $restore = 'UPDATE forecast_items SET archived_at = NULL WHERE user_id = '.DB::getPdo()->quote($user->id);
        $script = [
            '2026-11-10T12:00:00Z' => [],
            '2026-11-10T12:30:00Z' => ['snooze' => '2027-02'],
            '2026-12-31T23:59:00Z' => [],
            '2027-01-01T00:00:00Z' => [],
            '2027-01-01T08:00:00Z' => [],
            '2027-01-01T08:01:00Z' => [],
            '2027-01-02T09:00:00Z' => ['archive' => true],
            '2027-01-05T09:07:00Z' => ['restore' => true],
            '2027-01-06T09:00:00Z' => ['archive' => true],
            '2027-01-15T09:07:00Z' => ['restore' => true],
            '2027-01-15T10:00:00Z' => [],
        ];
        $instants = array_map(fn (string $when): CarbonImmutable => CarbonImmutable::parse($when), array_keys($script));
    }

    // Instants the run itself adds: the days a snooze ends on, to the minute.
    $boundaries = [];
    $forced = [];
    $queue = $instants;
    while ($queue !== [] && count($runs) < 18) {
        usort($queue, fn (CarbonImmutable $a, CarbonImmutable $b): int => $a <=> $b);
        $at = array_shift($queue);
        $onBoundary = isset($boundaries[$at->toIso8601ZuluString()]);
        $comesBack = isset($forced[$at->toIso8601ZuluString()]);
        $step = $script[$at->toIso8601ZuluString()] ?? [];
        $ops = [];
        // INSERTs describe rows a factory already wrote here; the others are run and recorded.
        $exec = function (array $statements) use (&$ops): void {
            foreach (array_filter($statements) as $statement) {
                if (! str_starts_with($statement, 'INSERT')) {
                    DB::unprepared($statement);
                }
                $ops[] = $statement;
            }
        };
        Carbon::setTestNow($at);

        // What the user did since the last run.
        if ($scripted) {
            if (isset($step['archive'])) {
                $exec([sprintf($archive, DB::getPdo()->quote($at->format('Y-m-d H:i:s')))]);
            }
            if (isset($step['restore'])) {
                $exec([$restore]);
            }
        } elseif ($runs !== [] && ($onBoundary || $comesBack || $maybe(70))) {
            $account = $pick($liquid);
            // On a boundary a new month falls short inside what was put away.
            switch ($onBoundary ? 1 : ($comesBack ? 7 : mt_rand(1, 8))) {
                case 1:
                case 2:
                    $line = $addLine($account, -mt_rand(10, 400) * 1000, ForecastCalendar::addDays($at->toDateString(), mt_rand(1, 120)), ForecastFrequency::Once, 'Charge '.mt_rand(100, 999));
                    $exec([$insert('forecast_items', 'id', [$line->id]), $insert('forecast_item_versions', 'forecast_item_id', [$line->id])]);
                    break;
                case 3:
                    $line = $addLine($account, mt_rand(100, 900) * 1000, ForecastCalendar::addDays($at->toDateString(), mt_rand(1, 120)), ForecastFrequency::Once, 'Windfall '.mt_rand(100, 999));
                    $exec([$insert('forecast_items', 'id', [$line->id]), $insert('forecast_item_versions', 'forecast_item_id', [$line->id])]);
                    break;
                case 4:
                    $victim = ForecastItem::query()->where('user_id', $user->id)->whereNull('archived_at')->inRandomOrder()->first();
                    if ($victim !== null) {
                        $all = $maybe(50);
                        $exec(['UPDATE forecast_items SET archived_at = '.DB::getPdo()->quote($at->format('Y-m-d H:i:s')).' WHERE '.($all ? 'user_id = '.DB::getPdo()->quote($user->id) : 'id = '.DB::getPdo()->quote($victim->id))]);
                        // It comes back within the week, or after it: the same problem, or a new one.
                        $back = $at->addDays($maybe(50) ? 3 : 9)->addMinutes(7);
                        $forced[$back->toIso8601ZuluString()] = true;
                        $queue[] = $back;
                    }
                    break;
                case 5:
                    $minimum = mt_rand(0, 300) * 1000;
                    $quoted = DB::getPdo()->quote($account->id);
                    $exec(ForecastAccountSetting::query()->where('account_id', $account->id)->exists()
                        ? ["UPDATE forecast_account_settings SET minimum_balance = {$minimum} WHERE account_id = {$quoted}"]
                        : (function () use ($account, $minimum, $insert): array {
                            ForecastAccountSetting::query()->create(['account_id' => $account->id, 'minimum_balance' => $minimum]);

                            return [$insert('forecast_account_settings', 'account_id', [$account->id])];
                        })());
                    break;
                case 7:
                case 8:
                    // What was put away comes back.
                    $exec(['UPDATE forecast_items SET archived_at = NULL WHERE user_id = '.DB::getPdo()->quote($user->id)]);
                    break;
                default:
                    $wants = (int) ! UserSetting::query()->where('user_id', $user->id)->value('forecast_notify_email');
                    $exec(["UPDATE user_settings SET forecast_notify_email = {$wants} WHERE user_id = ".DB::getPdo()->quote($user->id)]);
            }
        }

        $knownBell = DB::table('notifications')->where('notifiable_id', $user->id)->pluck('id')->all();
        Mail::fake();
        Artisan::call('forecast:refresh');

        $user = $user->fresh();
        $bell = DB::table('notifications')->where('notifiable_id', $user->id)->whereNotIn('id', $knownBell)->orderBy('created_at')->get()->map(function (object $row) use ($keyOf): array {
            $data = json_decode($row->data, true);

            return [
                'type' => $row->type,
                'month' => $data['month'],
                'alerts' => array_map($keyOf, $data['alerts']),
                'signature' => $data['signature'],
                'ids' => array_combine(array_map($keyOf, $data['alerts']), $data['alerts']),
                'parts' => array_map(fn (string $id): array => [$keyOf($id), ForecastAlert::query()->find($id)->first_seen_at->toIso8601String()], $data['alerts']),
                'created_at' => $row->created_at,
            ];
        })->all();

        $inLocale = function (string $locale, Closure $callback): string {
            $previous = app()->getLocale();
            app()->setLocale($locale);
            try {
                return $callback();
            } finally {
                app()->setLocale($previous);
            }
        };
        $mails = Mail::queued(ForecastAlertEmail::class)->map(function (ForecastAlertEmail $mail) use ($keyOf, $inLocale): array {
            return [
                'to' => $mail->to[0]['address'],
                'month' => $mail->month,
                'monthsAway' => $mail->monthsAway,
                'belowMinimum' => $mail->belowMinimum,
                'alerts' => array_map($keyOf, $mail->alertIds),
                'subject' => $inLocale($mail->locale ?? 'en', fn (): string => $mail->envelope()->subject),
                'html' => $inLocale($mail->locale ?? 'en', fn (): string => $mail->render()),
                            ];
        })->all();

        $alerts = $alertRows($user);
        $card = app(ForecastDashboardAlert::class)->for($user);
        $snooze = null;
        // Any open alert may be put off, not just the card's: the ones two months ahead or more can be.
        $far = ForecastAlert::query()->where('user_id', $user->id)->whereNull('resolved_at')
            ->where('month', '>=', ForecastCalendar::monthStart($at->setTimezone($user->timezone)->toDateString(), 2))->get();
        if ($scripted) {
            $far = isset($step['snooze']) ? $far->filter(fn (ForecastAlert $alert): bool => $alert->month->format('Y-m') === $step['snooze'])->values() : collect();
        }
        if ($far->isNotEmpty() && ($scripted || $maybe(70))) {
            $alert = $scripted ? $far->first() : $far->random();
            $result = app(ForecastDashboardAlert::class)->snooze($alert, $user);
            $after = app(ForecastDashboardAlert::class)->for($user);
            unset($after['id']);
            $snooze = ['key' => $alert->key(), 'result' => $result, 'after' => $after];
            if ($result && ! $scripted) {
                $until = ForecastAlert::query()->find($alert->id)->snoozed_until->toDateString();
                foreach ([$local($until.' 00:00'), $local($until.' 00:00')->subMinute(), CarbonImmutable::parse($until.' 00:00', 'UTC'), CarbonImmutable::parse($until.' 00:00', 'UTC')->subMinute()] as $edge) {
                    if ($edge > $at && ! isset($boundaries[$edge->toIso8601ZuluString()])) {
                        $boundaries[$edge->toIso8601ZuluString()] = true;
                        $queue[] = $edge;
                    }
                }
            }
        }
        unset($card['id']);

        $spaceKey = "forecast:new-yearly-suggestions:{$user->id}:{$user->activeSpace()->id}";
        $runs[] = [
            'now' => $at->toIso8601ZuluString(),
            'ops' => $ops,
            'alerts' => $alerts,
            'bell' => $bell,
            'mails' => $mails,
            'card' => $card,
            'snooze' => $snooze,
            'afterSnooze' => $snooze === null ? null : $alertRows($user),
            'snapshots' => ForecastSnapshot::query()->where('user_id', $user->id)->orderBy('month')->get()->map(fn (ForecastSnapshot $snapshot): string => $snapshot->space_id.'|'.$snapshot->month->toDateString())->all(),
            'matches' => $matchRows($user),
            'count' => Cache::get($spaceKey),
        ];
    }

    $scenarios[] = ['user' => $user->id, 'space' => $spaceId, 'sql' => $sql, 'runs' => $runs];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

<?php

/*
 * The Transactions page's "Recurring charges" panel as PHP builds it, for
 * `recurring_charges_match_the_ones_php_presents` in `rust/tests/forecast_recurring_parity.rs`. For
 * each scenario of `forecast-scenarios.php`, charges that repeat the way bank feeds show them:
 * monthly, every two, three or six months or yearly; under a stable name with a changing reference, or
 * under nothing but numbers (found by amount and day instead); drifting a few days, across the turn
 * of the month, with a price rise, a refund, a missed month; some stopped, some transfers to
 * another account, some income. Then the user's kinds (theirs or the AI's) and the charges they
 * have seen. On several days at a random hour: the panel, and each charge's last 12 months. It
 * writes to a scratch database and rolls every scenario back. Regenerate from the repository root,
 * against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/forecast-recurring-by-php.php \
 *         > rust/tests/fixtures/forecast-recurring-by-php.json
 */

use App\Enums\RecurringChargeKind;
use App\Enums\RecurringChargeKindSource;
use App\Models\Account;
use App\Models\Category;
use App\Models\ForecastRecurringKind;
use App\Models\ForecastRecurringView;
use App\Models\Transaction;
use App\Services\Forecast\Data\RecurringCharge;
use App\Services\Forecast\ForecastAccounts;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\RecurringChargeHistory;
use App\Services\Forecast\RecurringCharges;
use App\Services\Forecast\RecurringChargesPresenter;
use Carbon\CarbonImmutable;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261216);

$names = ['Netflix.com', 'SPOTIFY AB', 'Gimnasio Basic-Fit', 'RECIBO IBERDROLA', 'Vodafone ES', 'Seguro Mapfre', 'Alquiler piso', 'iCloud Storage', 'Patreon* Membership', 'Comunidad Propietarios', 'Préstamo coche', 'The Economist', 'Agua Canal Isabel II', 'Amazon Prime'];
$noise = fn (): string => $pick(['', '', ' REF '.mt_rand(10_000, 99_999), ' '.mt_rand(1, 28).'/'.mt_rand(1, 12), ' Nº'.mt_rand(1, 999), ' '.$pick(['enero', 'FEB', 'Sept', 'mayo'])]);

$scenarios = [];
for ($index = 0; $index < 24; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts, 'accountIds' => $accountIds, 'sql' => $sql] = $seedScenario();
    $included = app(ForecastAccounts::class)->included($user, $spaceId)->modelKeys();
    $categoryIds = Category::query()->where('user_id', $user->id)->pluck('id')->all();
    $latest = max($starts);

    $created = [];
    unset($previous);
    foreach ($included === [] ? [] : range(1, mt_rand(4, 12)) as $count) {
        $account = Account::query()->find($pick($included));
        $months = $pick([1, 1, 1, 1, 2, 3, 6, 12, 12]);
        $name = $pick($names);
        $numbersOnly = $maybe(30);
        // Some charges cost the same, so the panel falls back to their names.
        $amount = $maybe(30) ? $pick([-999, -1299, -4500]) : -mt_rand(3, 1500) * 100 + ($maybe(30) ? mt_rand(1, 99) : 0);
        $steady = false;
        // Some move so much that three of them prove nothing.
        $scattered = $maybe(15);
        // Some cost exactly what the previous one did, on the same schedule.
        if (isset($previous) && $maybe(25)) {
            [$amount, $months] = $previous;
            $steady = true;
        }
        $previous = [$amount, $months];
        $anchor = $maybe(30) ? $pick([28, 29, 30, 31, 1, 2]) : mt_rand(1, 28);
        $charges = mt_rand(2, match ($months) {
            12 => 3, 6 => 5, default => 14
        });
        // The last charge is a period or so before the latest day the panel is shown on; some stopped long ago.
        $last = ForecastCalendar::addDays($latest, -mt_rand(0, $maybe(15) ? 200 : 20) - 28 * ($months - 1));
        $income = $maybe(12);
        $other = collect($accountIds)->first(fn (string $id): bool => $id !== $account->id);
        $transfer = $other !== null && $maybe(15);
        // Some transfers have the other side on every charge, some on about half of them.
        $legShare = $pick([100, 100, 50]);
        $income = $income || ($transfer && $maybe(50));
        for ($charge = $charges - 1; $charge >= 0; $charge--) {
            if ($maybe(5)) {
                continue;
            }
            $month = ForecastCalendar::addMonths(substr($last, 0, 8).'01', -$charge * $months);
            $date = ForecastCalendar::addDays(ForecastCalendar::onDay($month, $anchor), $maybe(40) ? mt_rand(-3, 3) : 0);
            $charged = match (true) {
                $steady => $amount,
                $scattered => (int) round($amount * mt_rand(20, 100) / 100),
                $maybe(80) => $amount,
                default => (int) round($amount * mt_rand(85, 115) / 100),
            };
            $charged = $income ? -$charged : $charged;
            $description = $numbersOnly ? mt_rand(10_000_000, 99_999_999).' '.mt_rand(1, 9) : $name.$noise();
            $created[] = Transaction::factory()->create([
                'user_id' => $user->id, 'space_id' => $spaceId, 'account_id' => $account->id,
                'category_id' => $maybe(70) ? $pick($categoryIds) : null, 'description' => $description,
                'creditor_name' => $maybe(10) ? $name : null, 'transaction_date' => $date, 'amount' => $charged,
                'currency_code' => $account->currency_code, 'notes' => null,
            ])->id;
            // On a half share, every other charge has its other side.
            if ($transfer && ($legShare === 100 || $charge % 2 === 0)) {
                $created[] = Transaction::factory()->create([
                    'user_id' => $user->id, 'space_id' => $spaceId, 'account_id' => $other, 'category_id' => null,
                    'description' => 'Transferencia '.mt_rand(), 'transaction_date' => $date, 'amount' => -$charged,
                    'currency_code' => $account->currency_code, 'notes' => null,
                ])->id;
            }
            if ($maybe(4)) {
                $created[] = Transaction::factory()->create([
                    'user_id' => $user->id, 'space_id' => $spaceId, 'account_id' => $account->id, 'category_id' => null,
                    'description' => $name.' refund', 'transaction_date' => ForecastCalendar::addDays($date, 3), 'amount' => -$charged,
                    'currency_code' => $account->currency_code, 'notes' => null, 'deleted_at' => $maybe(30) ? now() : null,
                ])->id;
            }
        }
    }

    // What the user (or the AI) made of some charges, and which ones they have seen.
    Carbon::setTestNow(CarbonImmutable::parse($latest.' 12:00:00', $user->timezone)->utc());
    $keys = array_map(fn (RecurringCharge $charge): string => $charge->key, app(RecurringCharges::class)->for($user->fresh(), $spaceId));
    foreach ($keys as $key) {
        if ($maybe(40)) {
            ForecastRecurringKind::query()->create([
                'user_id' => $user->id, 'space_id' => $spaceId, 'charge_key' => $key,
                'kind' => $maybe(80) ? $pick(RecurringChargeKind::cases()) : null,
                'source' => $pick(RecurringChargeKindSource::cases()),
            ]);
        }
        if ($maybe(50)) {
            ForecastRecurringView::query()->insert(['id' => (string) Str::uuid7(), 'user_id' => $user->id, 'space_id' => $spaceId, 'charge_key' => $key, 'seen_at' => now()]);
        }
    }
    $sql = [
        ...$sql,
        ...array_values(array_filter([
            $insert('transactions', 'id', $created),
            $insert('forecast_recurring_kinds', 'user_id', [$user->id]),
            $insert('forecast_recurring_views', 'user_id', [$user->id]),
        ])),
    ];

    // The charges are kept from one day to the next, for three days.
    Cache::flush();
    $days = [];
    foreach ($starts as $start) {
        $now = CarbonImmutable::parse($start.' '.mt_rand(0, 23).':'.mt_rand(10, 59).':00', $user->timezone)->utc();
        Carbon::setTestNow($now);
        $user = $user->fresh();
        $charges = app(RecurringCharges::class)->for($user, $spaceId);
        $days[] = [
            'now' => $now->toIso8601ZuluString(),
            'panel' => app(RecurringChargesPresenter::class)->present($user, $spaceId),
            'histories' => array_map(fn (RecurringCharge $charge): array => ['key' => $charge->key, 'history' => app(RecurringChargeHistory::class)->of($user, $charge)], $charges),
        ];
    }

    $scenarios[] = ['user' => $user->id, 'space' => $spaceId, 'sql' => $sql, 'days' => $days];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

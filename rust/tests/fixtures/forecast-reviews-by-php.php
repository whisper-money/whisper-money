<?php

/*
 * What the forecast review and the cash-flow page show as PHP builds them, for
 * `forecast_reviews_match_the_ones_php_presents` in `rust/tests/forecast_review_parity.rs`. For each
 * scenario of `forecast-scenarios.php`, with today's exchange rates on file (some currencies
 * missing) and charges paid about a year apart (described the way banks do, some by their
 * creditor, some dismissed or already planned, some transfers), on several days at a random
 * hour: the yearly suggestions, the review of every account and of one, and the rest of the month.
 * Also the stable tokens and the fingerprint of random bank descriptions. It writes to a scratch
 * database and rolls every scenario back. Regenerate from the repository root, against a migrated
 * scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/forecast-reviews-by-php.php \
 *         > rust/tests/fixtures/forecast-reviews-by-php.json
 */

use App\Enums\ForecastFrequency;
use App\Enums\ForecastItemSource;
use App\Enums\ForecastSuggestionKind;
use App\Models\Account;
use App\Models\Category;
use App\Models\ExchangeRate;
use App\Models\ForecastDismissal;
use App\Models\ForecastItem;
use App\Models\Transaction;
use App\Services\Ai\DescriptionTokenizer;
use App\Services\ExchangeRateService;
use App\Services\Forecast\Data\ForecastCandidate;
use App\Services\Forecast\DescriptionFingerprint;
use App\Services\Forecast\ForecastAccounts;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\ForecastRestOfMonth;
use App\Services\Forecast\ForecastReviewPresenter;
use App\Services\Forecast\ForecastSuggestions;
use Carbon\CarbonImmutable;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261215);

/** Bank descriptions of a yearly charge: the same counterparty, with what changes every year. */
$describe = function () use ($pick, $maybe): array {
    $name = $pick(['RECIBO IBERDROLA', 'Seguro Hogar Mapfre', 'Amazon Prime', 'IBI Ayuntamiento', 'Cuota Colegio Médicos', 'Licence Adobe', 'Assurance Auto MAAF', 'Dominio whisper.money', 'Netflix.com', 'Señal TV Año', 'Ⅻ Club Náutico', 'Zürich Versicherung']);
    $noise = fn (): string => $pick([
        '', ' REF '.mt_rand(10_000, 99_999), ' ref. '.mt_rand(1000, 9999).' - 0'.mt_rand(1, 9).'/1'.mt_rand(0, 2),
        ' '.$pick(['ENERO', 'febrero', 'Sept', 'décembre', 'Mar', 'mayo']).' '.mt_rand(2024, 2027), ' Nº'.mt_rand(1, 99),
        '-'.mt_rand(10, 99).'/'.mt_rand(10, 12), ' ٣'.mt_rand(1, 9), ' １２'.mt_rand(0, 9), "\u{00A0}TXN ".mt_rand(1, 999), "\t#".mt_rand(1, 9).'A',
    ]);
    $creditor = $maybe(25) ? $pick(['Iberdrola Clientes SAU', 'MAPFRE ESPAÑA', ' Amazon EU ', '', "Netflix\u{00A0}", "\u{000C}Spotify", "\u{00A0}"]) : null;

    return [$name.$noise(), $name.$noise(), $creditor];
};

$scenarios = [];
for ($index = 0; $index < 16; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts, 'accountIds' => $accountIds, 'sql' => $sql] = $seedScenario();

    $base = strtolower($user->currency_code);
    foreach ($starts as $start) {
        $rates = [];
        foreach (['eur', 'usd', 'jpy'] as $currency) {
            if ($currency !== $base && $maybe(85)) {
                $rates[$currency] = round(mt_rand(5, 15_000) / 100, 2);
            }
        }
        ExchangeRate::query()->create(['base_currency' => $base, 'date' => $start, 'rates' => $rates]);
    }
    $included = app(ForecastAccounts::class)->included($user, $spaceId)->modelKeys();
    $live = Account::query()->whereIn('id', $accountIds)->get()->all();
    $categoryIds = Category::query()->where('user_id', $user->id)->pluck('id')->all();

    $yearly = [];
    $known = [];
    foreach ($included === [] ? [] : range(1, mt_rand(2, 7)) as $count) {
        $account = Account::query()->find($pick($included));
        [$earlierDescription, $laterDescription, $creditor] = $describe();
        $later = ForecastCalendar::addDays($pick($starts), -mt_rand(0, 60));
        $earlier = ForecastCalendar::addDays($later, -mt_rand(320, 410));
        $amount = -mt_rand(25, 900) * 100 * ($maybe(10) ? 1000 : 1);
        $earlierAmount = (int) round($amount * mt_rand(80, 120) / 100);
        $income = $maybe(10);
        foreach ([[$earlier, $earlierAmount, $earlierDescription], [$later, $amount, $laterDescription]] as [$date, $charged, $description]) {
            $yearly[] = Transaction::factory()->create([
                'user_id' => $user->id,
                'space_id' => $spaceId,
                'account_id' => $account->id,
                // Two categories tie: the later one names the line.
                'category_id' => $maybe(70) ? $pick($categoryIds) : null,
                'description' => $description,
                'creditor_name' => $creditor,
                'transaction_date' => $date,
                'amount' => $income ? -$charged : $charged,
                'currency_code' => $account->currency_code,
                'notes' => null,
            ])->id;
        }
        // The other leg of a yearly transfer, on another account of the user's.
        $other = collect($live)->first(fn (Account $candidate): bool => $candidate->id !== $account->id && $candidate->deleted_at === null);
        if ($other !== null && $maybe(20)) {
            foreach ([[$earlier, $earlierAmount], [$later, $amount]] as [$date, $charged]) {
                $yearly[] = Transaction::factory()->create([
                    'user_id' => $user->id, 'space_id' => $spaceId, 'account_id' => $other->id, 'category_id' => null,
                    'description' => 'Traspaso '.mt_rand(), 'transaction_date' => $date, 'amount' => -$charged,
                    'currency_code' => $other->currency_code, 'notes' => null,
                ])->id;
            }
        }
        $fingerprint = app(DescriptionFingerprint::class)->of($laterDescription, $creditor);
        if ($maybe(20)) {
            ForecastDismissal::query()->create(['user_id' => $user->id, 'space_id' => $spaceId, 'fingerprint' => $fingerprint, 'kind' => $pick([ForecastSuggestionKind::Annual, ForecastSuggestionKind::Transfer])]);
        } elseif ($maybe(40)) {
            $known[] = ForecastItem::factory()->frequency(ForecastFrequency::Yearly)->amount($amount)->create([
                'user_id' => $user->id, 'space_id' => $spaceId, 'account_id' => $maybe(75) ? $account->id : $pick($included),
                'name' => 'Planned '.mt_rand(), 'fingerprint' => $fingerprint, 'source' => ForecastItemSource::Suggested,
                'archived_at' => $maybe(30) ? now() : null,
                'deleted_at' => $maybe(35) ? now() : null,
            ])->id;
        }
    }
    $sql = [
        ...$sql,
        ...array_values(array_filter([
            $insert('exchange_rates', 'base_currency', [$base]),
            $insert('transactions', 'id', $yearly),
            $insert('forecast_dismissals', 'user_id', [$user->id]),
            $insert('forecast_items', 'id', $known),
            $insert('forecast_item_versions', 'forecast_item_id', $known),
        ])),
    ];

    // A user who deleted every line: no review prompt, no rest of the month.
    if ($maybe(15)) {
        ForecastItem::query()->where('user_id', $user->id)->delete();
        $sql[] = sprintf("UPDATE forecast_items SET deleted_at = '%s' WHERE user_id = '%s'", now()->toDateTimeString(), $user->id);
    }

    $days = [];
    foreach ($starts as $start) {
        $now = CarbonImmutable::parse($start.' '.mt_rand(0, 23).':'.mt_rand(10, 59).':00', $user->timezone)->utc();
        Carbon::setTestNow($now);
        app()->forgetInstance(ExchangeRateService::class);
        $user = $user->fresh();
        $one = $pick([...$included, ...$accountIds, null]);
        $days[] = [
            'now' => $now->toIso8601ZuluString(),
            'suggestions' => array_map(fn (ForecastCandidate $candidate): array => $candidate->toArray(), app(ForecastSuggestions::class)->for($user, $spaceId)),
            'review' => app(ForecastReviewPresenter::class)->present($user, $spaceId),
            'account' => $one,
            'reviewOfOne' => app(ForecastReviewPresenter::class)->present($user, $spaceId, $one),
            'restOfMonth' => app(ForecastRestOfMonth::class)->for($user),
        ];
    }

    $scenarios[] = ['user' => $user->id, 'space' => $spaceId, 'sql' => $sql, 'days' => $days];
    DB::rollBack();
}

$fragments = ['RECIBO', 'Iberdrola', 'ref.', 'REF', '88412', '01/12', 'IBERDROLA-01/12', 'Señal', 'Ñandú', 'Café', 'CAFÉ', 'Ⅻ', '٣٤', '１２３', 'x2', 'b2b', 'mayo', 'MAYO', 'mar', 'Sept', 'août', 'número', 'Número', 'Operación', 'TXN', 'ab', 'abc', 'İstanbul', 'Straße', 'ǅemal', "\u{00A0}", "\t", "\n", ' ', '  ', '-', '/', '.', '*', '#', '😀', 'α-β', 'ﬁnance', 'ÉCOLE'];
$descriptions = [];
for ($index = 0; $index < 400; $index++) {
    $description = implode($pick(['', ' ', ' ', ' ', '-']), array_map(fn (): string => $pick($fragments), range(1, mt_rand(1, 6))));
    $creditor = $maybe(30) ? implode(' ', array_map(fn (): string => $pick($fragments), range(1, mt_rand(1, 3)))) : null;
    $descriptions[] = [
        'description' => $description,
        'creditor' => $creditor,
        'stableTokens' => app(DescriptionTokenizer::class)->stableTokens($description),
        'fingerprint' => app(DescriptionFingerprint::class)->of($description, $creditor),
    ];
}

echo json_encode(['scenarios' => $scenarios, 'descriptions' => $descriptions], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

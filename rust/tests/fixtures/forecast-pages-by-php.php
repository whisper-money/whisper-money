<?php

/*
 * The forecast page's `forecast` and `projectionInput` props as PHP's ForecastPresenter builds them,
 * for `forecast_pages_match_the_ones_php_presents` in `rust/tests/forecast_page_parity.rs`. For each
 * scenario of `forecast-scenarios.php` (a Pro user or not, in one of several timezones, with today's
 * exchange rates on file, some currencies missing from them), the page on several days at a random
 * hour, for the default view, `all`, `mine`, one included account and one the forecast leaves out,
 * over 3, 6 or 12 months. A view PHP answers with a 404 is recorded as such. It writes to a scratch
 * database and rolls every scenario back. Regenerate from the repository root, against a migrated
 * scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/forecast-pages-by-php.php \
 *         > rust/tests/fixtures/forecast-pages-by-php.json
 */

use App\Enums\ForecastFrequency;
use App\Enums\ForecastItemSource;
use App\Models\ExchangeRate;
use App\Models\ForecastItem;
use App\Models\ForecastItemVersion;
use App\Services\ExchangeRateService;
use App\Services\Forecast\ForecastAccounts;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\ForecastPresenter;
use Carbon\CarbonImmutable;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Symfony\Component\HttpKernel\Exception\HttpException;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261214);
config(['subscriptions.enabled' => true]);

$scenarios = [];
for ($index = 0; $index < 18; $index++) {
    DB::beginTransaction();
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts, 'accountIds' => $accountIds, 'sql' => $sql] = $seedScenario();

    $isPro = $maybe(50);
    if ($isPro) {
        $user->subscriptions()->create(['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_status' => 'active', 'stripe_price' => 'price_factory']);
    }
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
    // Big charges that come seldom (yearly, quarterly, once) are what the warnings name as causes.
    $seldom = [];
    foreach ($included === [] || $maybe(40) ? [] : range(0, mt_rand(0, 5)) as $count) {
        $item = ForecastItem::factory()->frequency($pick([ForecastFrequency::Once, ForecastFrequency::Yearly, ForecastFrequency::Quarterly, ForecastFrequency::Bimonthly]))->create([
            'user_id' => $user->id,
            'space_id' => $spaceId,
            'account_id' => $pick($included),
            'name' => 'Seldom '.mt_rand(),
            'anchor_date' => ForecastCalendar::addDays($pick($starts), mt_rand(-20, 40)),
            'source' => ForecastItemSource::Manual,
        ]);
        ForecastItemVersion::query()->create(['forecast_item_id' => $item->id, 'effective_from' => $item->anchor_date, 'amount' => -mt_rand(2000, 40_000) * 100]);
        $seldom[] = $item->id;
    }
    $sql = [
        ...$sql,
        ...array_values(array_filter([
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('exchange_rates', 'base_currency', [$base]),
            $insert('forecast_items', 'id', $seldom),
            $insert('forecast_item_versions', 'forecast_item_id', $seldom),
        ])),
    ];

    $excluded = array_values(array_diff($accountIds, $included));
    $pages = [];
    foreach ($starts as $start) {
        $now = CarbonImmutable::parse($start.' '.mt_rand(0, 23).':'.mt_rand(10, 59).':00', $user->timezone)->utc();
        Carbon::setTestNow($now);
        app()->forgetInstance(ExchangeRateService::class);
        $views = [null, ForecastPresenter::ALL_ACCOUNTS, ForecastPresenter::MY_ACCOUNTS];
        if ($included !== []) {
            $views[] = $pick($included);
        }
        if ($excluded !== []) {
            $views[] = $pick($excluded);
        }
        foreach ($views as $account) {
            $horizon = $pick([3, 6, 12]);
            try {
                $page = app(ForecastPresenter::class)->present($user->fresh(), $spaceId, $account, $horizon);
            } catch (HttpException $exception) {
                $page = ['status' => $exception->getStatusCode()];
            }
            $pages[] = ['now' => $now->toIso8601ZuluString(), 'account' => $account, 'horizon' => $horizon, 'page' => $page];
        }
    }

    $scenarios[] = ['user' => $user->id, 'space' => $spaceId, 'isPro' => $isPro, 'sql' => $sql, 'pages' => $pages];
    DB::rollBack();
}

echo json_encode($scenarios, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

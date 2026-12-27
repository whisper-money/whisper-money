<?php

/*
 * What simulating on the forecast page answers in PHP, for `simulating_answers_as_php_does` in
 * `rust/tests/forecast_simulation_parity.rs`. For each scenario of `forecast-scenarios.php` (Pro or
 * not, with today's exchange rates on file), requests made as the user in one session: simulate a
 * line or a change to one (fields the rules refuse included), keep it as simulated or as changed
 * since, discard it, and at times time passing, or the line changed being archived, under the
 * simulation. After each, the page's `simulation`, `forecast` and `projectionInput` for a random
 * view, and after a write the user's lines. A step's new line, if it stored one, is in `created`. The
 * last scenarios send their requests as a form does, every value as text (`form`). It
 * writes to a scratch database and rolls every scenario back. Regenerate from the repository root,
 * against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/forecast-simulations-by-php.php \
 *         > rust/tests/fixtures/forecast-simulations-by-php.json
 */

use App\Enums\ForecastFrequency;
use App\Features\Forecast;
use App\Models\ExchangeRate;
use App\Models\ForecastItem;
use App\Services\ExchangeRateService;
use App\Services\Forecast\ForecastAccounts;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\ForecastEditWindow;
use App\Services\Forecast\ForecastPresenter;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Laravel\Pennant\Feature;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261225);
config(['app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array', 'subscriptions.enabled' => true]);

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};

$worlds = [];
for ($index = 0; $index < 20; $index++) {
    $asForm = $index >= 14;
    DB::beginTransaction();
    fake()->unique(true);
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts, 'accountIds' => $accountIds, 'sql' => $sql] = $seedScenario();
    DB::table('users')->where('id', $user->id)->update(['paywall_seen_at' => now(), 'locale' => 'en', 'format_locale' => 'en-US']);
    Feature::for($user)->activate(Forecast::class);
    if ($maybe(70)) {
        $user->subscriptions()->create(['type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_status' => 'active', 'stripe_price' => 'price_factory']);
    }
    $base = strtolower($user->currency_code);
    foreach ($starts as $start) {
        $rates = [];
        foreach (array_diff(['eur', 'usd', 'jpy'], [$base]) as $currency) {
            if ($maybe(85)) {
                $rates[$currency] = round(mt_rand(5, 15_000) / 100, 2);
            }
        }
        ExchangeRate::query()->create(['base_currency' => $base, 'date' => $start, 'rates' => $rates]);
    }
    $sql = [
        ...array_values(array_filter($sql, fn (string $statement): bool => ! str_starts_with($statement, 'INSERT INTO `users`'))),
        ...array_values(array_filter([
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('exchange_rates', 'base_currency', [$base]),
            $insert('features', 'scope', [Feature::serializeScope($user)]),
        ])),
    ];
    array_unshift($sql, $insert('users', 'id', [$user->id]));

    $included = app(ForecastAccounts::class)->included($user, $spaceId)->modelKeys();
    $categoryIds = DB::table('categories')->where('user_id', $user->id)->orderBy('id')->pluck('id')->all();
    $start = $starts[0];
    $now = CarbonImmutable::parse($start.' '.mt_rand(0, 23).':'.mt_rand(10, 59).':00', $user->timezone)->utc();
    $first = $now;
    $lines = fn () => ForecastItem::query()->where('user_id', $user->id)->where('space_id', $spaceId)->orderBy('id')->get();
    $state = fn (): array => [
        'items' => DB::table('forecast_items')->where('user_id', $user->id)
            ->selectRaw("concat_ws('|', id, account_id, coalesce(destination_account_id, '-'), destination_external, coalesce(category_id, '-'), name, kind, frequency, anchor_date, coalesce(ends_on, '-'), source, confidence, date_window_days, amount_tolerance, coalesce(json_extract(match_rules_json, '$.*'), '-'), coalesce(date(archived_at), '-')) as line")->pluck('line')->sort()->values()->all(),
        'versions' => DB::table('forecast_item_versions')->whereIn('forecast_item_id', DB::table('forecast_items')->where('user_id', $user->id)->select('id'))
            ->selectRaw("concat_ws('|', forecast_item_id, effective_from, amount) as line")->pluck('line')->sort()->values()->all(),
        'overrides' => DB::table('forecast_item_overrides')->whereIn('forecast_item_id', DB::table('forecast_items')->where('user_id', $user->id)->select('id'))
            ->selectRaw("concat_ws('|', forecast_item_id, occurrence_date, coalesce(amount, '-'), coalesce(moved_to, '-'), skipped) as line")->pluck('line')->sort()->values()->all(),
    ];

    $newLine = function () use ($pick, $maybe, $included, $accountIds, $categoryIds, &$now, $user): array {
        $today = $now->setTimezone($user->timezone)->toDateString();
        $type = $pick(['expense', 'income', 'transfer', 'transfer']);
        $account = $included !== [] && $maybe(95) ? $pick($included) : $pick($accountIds);
        $currency = DB::table('accounts')->where('id', $account)->value('currency_code');
        $others = DB::table('accounts')->whereIn('id', $included)->where('id', '!=', $account)->where('currency_code', $currency)->orderBy('id')->pluck('id')->all();
        $date = ForecastCalendar::addDays($today, mt_rand(0, $user->fresh()->hasProPlan() ? 200 : 32));
        $line = [
            'type' => $type, 'account_id' => $account, 'amount' => mt_rand(1, 3000) * $pick([1, 7, 100, 1000, 5000]), 'date' => $date,
            'frequency' => $type === 'transfer' ? $pick(ForecastFrequency::cases())->value : $pick(['once', 'yearly']),
        ];
        if ($type !== 'transfer' || $maybe(40)) {
            $line['name'] = $pick(['Alquiler piso', 'Netflix', '  New car ', 'Año nuevo', 'x']);
        }
        if ($type === 'transfer') {
            $line += $others !== [] && $maybe(80) ? ['destination_account_id' => $pick($others)] : ['destination_external' => $pick([true, 1, '1'])];
        } elseif ($categoryIds !== [] && $maybe(50)) {
            $line['category_id'] = $pick($categoryIds);
        }
        if ($maybe(20)) {
            $line['ends_on'] = $maybe(80) ? ForecastCalendar::addDays($date, mt_rand(0, 300)) : null;
        }

        return $maybe(80) ? $line : [...$line, ...$pick([
            ['amount' => (string) $line['amount']], ['amount' => (float) $line['amount']], ['amount' => true], ['amount' => 0], ['amount' => -5], ['amount' => '1.5'], ['amount' => null],
            ['name' => '0'], ['name' => ''], ['name' => str_repeat('n', 256)], ['name' => 7], ['type' => 'loan'], ['date' => '2020-01-01'], ['date' => 'soon'],
            ['frequency' => 'monthly'], ['frequency' => 'hourly'], ['ends_on' => '2020-01-01'], ['account_id' => 'nope'], ['destination_account_id' => $account], ['category_id' => 'nope'], ['extra' => 'kept out'],
        ])];
    };
    $newChange = function (ForecastItem $item) use ($pick, $maybe, &$now, $user): array {
        $today = $now->setTimezone($user->timezone)->toDateString();
        $anchor = $item->anchor_date->toDateString();
        $upcoming = array_values(array_filter(
            $item->frequency === ForecastFrequency::Once ? [$anchor] : array_map(fn (int $nth): string => (string) $item->frequency->occurrence($anchor, $nth), range(0, 80)),
            fn (string $date): bool => ($item->ends_on === null || $date <= $item->ends_on->toDateString()) && $date <= ForecastCalendar::addDays($today, 330) && app(ForecastEditWindow::class)->allowsOccurrence($user->fresh(), $item, $date),
        ));
        $fromHere = $maybe(60);
        $change = ['scope' => $fromHere ? 'from_here' : 'occurrence', 'occurrence_date' => $upcoming !== [] && $maybe(95) ? $upcoming[mt_rand(0, min(5, count($upcoming) - 1))] : ForecastCalendar::addDays($today, mt_rand(-40, 40))];
        if ($maybe(75)) {
            $change['amount'] = $maybe(85) ? mt_rand(1, 2000) * $pick([100, 100, 1000]) : $pick([null, '2500', 12.0, true, 0, 'x']);
        }
        if ($maybe($fromHere ? 35 : 5)) {
            $change['frequency'] = $maybe(90) ? $pick(ForecastFrequency::cases())->value : null;
        }
        if ($maybe(35)) {
            $change['day'] = $maybe(90) ? mt_rand(1, 31) : $pick(['15', 32, null, true]);
        }

        return $change;
    };

    app('session.store')->flush();
    $steps = [];
    for ($number = 0; $number < 20; $number++) {
        Carbon::setTestNow($now);
        $live = $lines()->filter(fn (ForecastItem $item): bool => $item->archived_at === null && in_array($item->account_id, $included, true))->values();
        $any = $lines();
        $line = $live->isNotEmpty() && $maybe(95) ? $live[mt_rand(0, $live->count() - 1)] : ($any->isNotEmpty() ? $any[mt_rand(0, $any->count() - 1)] : null);

        $roll = mt_rand(1, 100);
        [$method, $path, $payload] = match (true) {
            $roll <= 34 || $line === null => ['POST', '/forecast/simulation', $newLine()],
            $roll <= 62 => ['POST', "/forecast/simulation/items/{$line->id}", $newChange($line)],
            $roll <= 77 => ['POST', '/forecast/simulation/apply', []],
            $roll <= 82 => ['POST', '/forecast/simulation/keep', $newLine()],
            $roll <= 88 => ['POST', "/forecast/simulation/items/{$line->id}/keep", $newChange($line)],
            $roll <= 92 => ['DELETE', '/forecast/simulation', []],
            $roll <= 96 => ['SQL', "UPDATE forecast_items SET archived_at = '2027-01-01 00:00:00' WHERE id = '".(session("forecast.simulation.{$user->id}.{$spaceId}")['item_id'] ?? $line->id)."'", []],
            default => ['WAIT', '', []],
        };
        if ($method === 'WAIT') {
            $now = $now->addDays(mt_rand(1, 20));
            Carbon::setTestNow($now);
        }

        $before = $lines()->modelKeys();
        $send = function (string $method, string $uri, array $payload = [], array $headers = [], bool $form = false) use ($client, $user) {
            Cache::flush();
            app()->forgetInstance(ExchangeRateService::class);
            app('auth')->forgetGuards();
            $client->flushHeaders();

            if ($form) {
                parse_str(http_build_query($payload), $fields);

                return $client->actingAs($user->fresh())->call($method, $uri, $fields, server: ['CONTENT_TYPE' => 'application/x-www-form-urlencoded', 'HTTP_ACCEPT' => 'application/json', 'HTTP_REFERER' => 'http://localhost/forecast']);
            }

            return $client->actingAs($user->fresh())->json($method, $uri, $payload, ['Referer' => 'http://localhost/forecast', ...$headers]);
        };
        $answer = null;
        if ($method === 'SQL') {
            DB::statement($path);
        } elseif ($method !== 'WAIT') {
            $response = $send($method, $path, $payload, form: $asForm);
            $answer = ['status' => $response->getStatusCode(), 'errors' => $response->getStatusCode() === 422 ? $response->json('errors') : null];
        }

        $account = $pick([null, ForecastPresenter::ALL_ACCOUNTS, ForecastPresenter::MY_ACCOUNTS, ...($included === [] ? [] : [$pick($included), $pick($included)])]);
        $view = '/forecast?'.http_build_query(array_filter(['account' => $account, 'horizon' => $pick([3, 6, 12])]));
        $page = $send('GET', $view, headers: ['X-Inertia' => 'true', 'X-Inertia-Version' => (string) Inertia\Inertia::getVersion(), 'X-Inertia-Partial-Component' => 'forecast/index', 'X-Inertia-Partial-Data' => 'simulation,forecast,projectionInput']);
        $steps[] = [
            'now' => $now->toIso8601ZuluString(), 'method' => $method, 'path' => $path, 'form' => $asForm, 'body' => $asForm ? http_build_query($payload) : json_encode((object) $payload, JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR),
            'answer' => $answer, 'created' => array_values(array_diff($lines()->modelKeys(), $before))[0] ?? null,
            'view' => $view, 'pageStatus' => $page->getStatusCode(),
            'page' => $page->getStatusCode() === 200 ? array_intersect_key($page->json('props'), ['simulation' => 1, 'forecast' => 1, 'projectionInput' => 1]) : null,
            'state' => $method === 'WAIT' || $method === 'SQL' ? null : $state(),
        ];
    }

    $worlds[] = ['user' => $user->id, 'sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}

$simulated = collect($worlds)->flatMap(fn (array $world): array => $world['steps']);
fwrite(STDERR, json_encode([
    'steps' => $simulated->count(), 'answers' => $simulated->countBy(fn (array $step): string => $step['method'].' '.($step['answer']['status'] ?? '-')),
    'pages' => $simulated->countBy('pageStatus'), 'created' => $simulated->whereNotNull('created')->count(),
    'verdicts' => $simulated->countBy(fn (array $step): string => isset($step['page']['simulation']) ? $step['page']['simulation']['verdict']['level'].'/'.$step['page']['simulation']['verdict']['reason'].'/'.$step['page']['simulation']['verdict']['alert']['effect'] : 'none'),
]));
echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";

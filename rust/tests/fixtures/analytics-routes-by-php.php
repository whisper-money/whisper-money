<?php

/*
 * What PHP answers on `/api/cashflow/*` and `/api/dashboard/*`, for `analytics_routes_parity.rs`:
 * the users of `forecast-scenarios.php`, with exchange rates, invested amounts, mortgages, homes and
 * shared balances, who ask each route for random ranges. Bounds come as plain days, with a time of
 * day or a timezone, in the other forms `strtotime` reads, or spoiled, as JSON or as a page visit,
 * in the three languages.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/analytics-routes-by-php.php \
 *         > rust/tests/fixtures/analytics-routes-by-php.json
 */

use App\Enums\AccountType;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Category;
use App\Models\ExchangeRate;
use App\Models\LoanDetail;
use App\Models\RealEstateDetail;
use App\Models\Transaction;
use App\Models\User;
use App\Models\UserSetting;
use App\Services\ExchangeRateService;
use App\Services\Forecast\ForecastCalendar;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\Concerns\InteractsWithAuthentication;
use Illuminate\Foundation\Testing\Concerns\MakesHttpRequests;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261224);
config(['app.debug' => false, 'cache.default' => 'array', 'session.driver' => 'array', 'app.url' => 'http://localhost']);
URL::forceRootUrl('http://localhost');

$client = new class($app)
{
    use InteractsWithAuthentication, MakesHttpRequests;

    public function __construct(public $app) {}
};

$ask = function (User $user, string $uri, bool $json) use ($client): array {
    Cache::flush();
    app('auth')->forgetGuards();
    app()->forgetInstance(ExchangeRateService::class);
    app('session')->driver()->flush();
    $client->actingAs($user->fresh());
    $response = $client->get($uri, ['Accept' => $json ? 'application/json' : 'text/html', 'Referer' => 'http://localhost/cashflow']);
    $isJson = str_contains((string) $response->headers->get('Content-Type'), 'json');
    $errors = session('errors')?->getBag('default')->getMessages();

    return [
        'uri' => $uri, 'json' => $json, 'status' => $response->getStatusCode(), 'cache' => $response->headers->get('Cache-Control'),
        'location' => $response->headers->get('Location'), 'errors' => $errors,
        'body' => $isJson ? json_decode((string) $response->getContent(), flags: JSON_THROW_ON_ERROR) : null,
    ];
};

$worlds = [];
for ($index = 0; $index < 12; $index++) {
    DB::beginTransaction();
    fake()->unique(true);
    Carbon::setTestNow('2026-01-01 00:00:00');
    ['user' => $user, 'spaceId' => $spaceId, 'starts' => $starts] = $seedScenario();
    $start = $pick($starts);
    $user->forceFill(['locale' => $pick(['en', 'en', 'es', 'fr'])])->save();
    if ($maybe(70)) {
        UserSetting::factory()->create(['user_id' => $user->id, 'include_loans_in_net_worth_chart' => $maybe(50), 'include_real_estate_in_net_worth_chart' => $maybe(50)]);
    }
    for ($month = -9; $month <= 2; $month++) {
        foreach (['eur', 'usd', 'jpy'] as $base) {
            $rates = [];
            foreach (['eur', 'usd', 'jpy'] as $currency) {
                if ($currency !== $base) {
                    $rates[$currency] = round(mt_rand(50, 1500) / 100, 2);
                }
            }
            ExchangeRate::query()->create(['base_currency' => $base, 'date' => ForecastCalendar::monthStart($start, $month), 'rates' => $rates]);
        }
    }

    // One account of each kind a chart draws in its own way, some first photographed days ago.
    $owned = ['user_id' => $user->id, 'space_id' => $spaceId];
    $drawn = [];
    foreach ([AccountType::Checking, AccountType::Investment, AccountType::Loan, AccountType::RealEstate] as $position => $type) {
        $drawn[$type->value] = $account = Account::factory()->create([
            ...$owned, 'type' => $type, 'name' => 'Drawn '.$type->value, 'currency_code' => $maybe(60) ? $user->currency_code : $pick(['EUR', 'USD', 'JPY']),
            'ownership_percentage' => $pick([100, 100, 33]), 'ownership_applies_to_balance' => $maybe(50), 'position' => 10 + $position,
            // At the edges of a day, where the timezone of a bound decides whether it was archived yet.
            'archived_at' => $maybe(30) ? $day($start, 25).$pick([' 00:00:00', ' 03:30:00', ' 22:30:00']) : null,
        ]);
        for ($date = $day($start, 40); $date <= ForecastCalendar::addDays($start, 25); $date = ForecastCalendar::addDays($date, mt_rand(1, 12))) {
            AccountBalance::factory()->create([
                'account_id' => $account->id, 'balance_date' => $date, 'balance' => mt_rand(100_000, 9_000_000),
                'invested_amount' => $type === AccountType::Investment && $maybe(60) ? mt_rand(100_000, 5_000_000) : null,
            ]);
        }
        if ($type === AccountType::Checking || $type === AccountType::Investment) {
            foreach (range(1, 6) as $_) {
                Transaction::factory()->create([...$owned, 'account_id' => $account->id, 'category_id' => null, 'currency_code' => $account->currency_code, 'amount' => mt_rand(-90_000, 90_000), 'transaction_date' => $day($start, 40)]);
            }
        }
    }
    if ($maybe(85)) {
        LoanDetail::factory()->create(['account_id' => $drawn['loan']->id, 'start_date' => $day('2024-06-15', 300)]);
    }
    if ($maybe(85)) {
        RealEstateDetail::factory()->create([
            'account_id' => $drawn['real_estate']->id, 'purchase_date' => '2020-01-01', 'revaluation_percentage' => $pick([null, 0, 2.5, -3.25]), 'linked_loan_account_id' => $maybe(70) ? $drawn['loan']->id : null,
        ]);
    }

    $now = CarbonImmutable::parse($start.' '.mt_rand(0, 23).':'.mt_rand(10, 59).':00', $user->timezone)->utc();
    Carbon::setTestNow($now);
    $stranger = User::factory()->create();
    $foreignAccount = Account::factory()->create(['user_id' => $stranger->id, 'space_id' => $stranger->activeSpace()->id]);
    $foreignCategory = Category::factory()->create(['user_id' => $stranger->id, 'space_id' => $stranger->activeSpace()->id]);

    $userIds = [$user->id, $stranger->id];
    $accountIds = Account::withTrashed()->whereIn('user_id', $userIds)->pluck('id')->all();
    $transactionIds = Transaction::withTrashed()->whereIn('user_id', $userIds)->pluck('id')->all();
    $budgetIds = DB::table('budgets')->where('user_id', $user->id)->pluck('id')->all();
    $spaceIds = DB::table('spaces')->whereIn('owner_id', $userIds)->pluck('id')->all();
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds), $insert('spaces', 'id', $spaceIds), $insert('space_user', 'space_id', $spaceIds),
        $insert('user_settings', 'user_id', $userIds), $insert('exchange_rates', 'base_currency', ['eur', 'usd', 'jpy']),
        $insert('banks', 'id', DB::table('accounts')->whereIn('id', $accountIds)->whereNotNull('bank_id')->distinct()->pluck('bank_id')->all()),
        $insert('accounts', 'id', $accountIds), $insert('account_balances', 'account_id', $accountIds),
        $insert('loan_details', 'account_id', $accountIds), $insert('real_estate_details', 'account_id', $accountIds),
        $insert('categories', 'user_id', $userIds), $insert('labels', 'user_id', $userIds),
        $insert('transactions', 'id', $transactionIds), $insert('label_transaction', 'transaction_id', $transactionIds),
        $insert('budgets', 'id', $budgetIds), $insert('budget_category', 'budget_id', $budgetIds), $insert('budget_label', 'budget_id', $budgetIds),
        $insert('budget_periods', 'budget_id', $budgetIds),
    ]));

    $categoryIds = DB::table('categories')->where('user_id', $user->id)->whereNull('deleted_at')->orderBy('id')->pluck('id')->all();
    $parentIds = DB::table('categories')->where('user_id', $user->id)->whereNotNull('parent_id')->orderBy('parent_id')->distinct()->pluck('parent_id')->all() ?: $categoryIds;
    $deletedIds = DB::table('categories')->where('user_id', $user->id)->whereNotNull('deleted_at')->pluck('id')->all() ?: [$foreignCategory->id];
    $category = fn (): mixed => $maybe(75) ? $pick($maybe(60) ? $parentIds : $categoryIds) : $pick([strtoupper($pick($parentIds)), $foreignCategory->id, $pick($deletedIds), (string) Str::uuid(), 'nope', '', ['a']]);
    $busyDays = array_map(
        fn (string $date): string => substr($date, 0, 10),
        DB::table('transactions')->where('user_id', $user->id)->whereNull('deleted_at')->whereBetween('transaction_date', [ForecastCalendar::monthStart($start, -1), $start])->orderBy('id')->pluck('transaction_date')->all(),
    ) ?: [$start];
    $times = [' 00:00:00', ' 00:00:00.5', ' 00:00:01', ' 09:15', 'T18:30:00Z', ' 23:59:59', 'T23:30:00-05:00', 'T01:00:00+02:00', 'T00:00:00+14:00', ' 00:00 EST', ' 6pm CEST', ' -11:00'];
    $spelled = [
        'j F Y', 'M j, Y', 'Y/n/j', 'Ymd', 'm/d/Y', 'd-m-Y', 'D, d M Y H:i:s O', '\@U', 'o-\WW-N',
    ];
    $range = function (int $longest) use ($pick, $maybe, $day, $start, $busyDays, $times, $spelled): array {
        $from = $pick([ForecastCalendar::monthStart($start, -mt_rand(0, 2)), $day($start, 20), $pick($busyDays)]);
        $to = $maybe(45) ? ForecastCalendar::horizonEnd($from, $longest > 60 ? mt_rand(1, 3) : 1) : ForecastCalendar::addDays($from, mt_rand(0, $longest));
        $range = ['from' => $from, 'to' => $to];
        if ($maybe(6)) {
            $range = ['from' => $to, 'to' => $from];
        }
        foreach ($range as $bound => $date) {
            $range[$bound] = match (true) {
                $maybe(35) => $date.$pick($times),
                $maybe(20) => CarbonImmutable::parse($date)->format($pick($spelled)),
                $maybe(5) => $pick(['', ' ', 'nope', 'yesterday', '2026-02-30', '10:30', ['a'], ' '.$date.' ', '0000-00-00']),
                default => $date,
            };
        }
        if ($maybe(3)) {
            unset($range[$pick(['from', 'to'])]);
        }

        return $range;
    };
    $sometimes = fn (int $percent, string $key, Closure $value): array => $maybe($percent) ? [$key => $value()] : [];
    $anAccount = fn (string $type): string => $maybe(94) ? $drawn[$type]->id : $pick([$foreignAccount->id, (string) Str::uuid(), 'nope']);
    $types = array_keys($drawn);

    $routes = [
        'cashflow/summary' => [2, fn (): array => $range(100)],
        'cashflow/sankey' => [3, fn (): array => [...$range(100), ...$sometimes(40, 'parent', $category), ...$sometimes(40, 'category_id', $category)]],
        'cashflow/trend' => [4, fn (): array => [
            ...($maybe(70) ? $range(300) : $sometimes(50, $pick(['from', 'to']), fn () => $pick([$start, $start.'T00:00:00+14:00', 'nope']))),
            // Exactly the longest trend, and one month over it.
            ...($maybe(25) ? ['from' => ForecastCalendar::monthStart($start, $pick([-23, -24])).$pick(['', 'T00:00:00+05:00', 'T00:00:00-05:00']), 'to' => $start] : []),
            ...$sometimes(40, 'months', fn () => $pick([1, 6, 24, '3', 25, 0, 'x', '', 2.5, ' 4 ', '+5', '06', ['1']])), ...$sometimes(30, 'category_id', $category),
        ]],
        'cashflow/breakdown' => [4, fn (): array => [
            ...$range(100), 'type' => $maybe(94) ? $pick(['income', 'expense', 'expense']) : $pick(['', 'INCOME', 'transfer', ['income']]),
            ...$sometimes(40, 'parent', $category), ...$sometimes(60, 'compare', fn () => $maybe(80) ? $pick(['1', '0']) : $pick(['true', '', 'x', ['1']])),
        ]],
        'cashflow/category' => [3, fn (): array => [...$range(100), ...$sometimes(96, 'category_id', $category)]],
        'dashboard/net-worth' => [3, fn (): array => $range(60)],
        'dashboard/net-worth-evolution' => [2, fn (): array => $range(100)],
        'dashboard/net-worth-daily-evolution' => [2, fn (): array => $range(12)],
        'dashboard/monthly-spending' => [2, fn (): array => $range(60)],
        'dashboard/top-categories' => [3, fn (): array => [...$range(100), ...$sometimes(50, 'parent', $category)]],
        'dashboard/account/%s/balance-evolution' => [4, fn (): array => $range(150)],
        'dashboard/account/%s/daily-balance-evolution' => [3, fn (): array => $range(20)],
    ];
    $asked = [];
    foreach ($routes as $route => [$count, $query]) {
        for ($call = 0; $call < $count; $call++) {
            $asked[] = $ask($user, rtrim('/api/'.sprintf($route, $anAccount($types[$call % 4])).'?'.http_build_query($query()), '?'), $maybe(92));
        }
    }
    // What chance reaches too seldom: whole months between two timezones, on the routes that compare
    // them, a range a fraction of a second backwards, and days before 1970.
    foreach (['cashflow/summary', 'cashflow/category', 'dashboard/net-worth', 'dashboard/monthly-spending', 'dashboard/top-categories', 'dashboard/net-worth-evolution'] as $route) {
        $offsets = $pick([['+01:00', '+02:00'], ['+02:00', '+01:00'], ['+14:00', '-05:00'], ['-05:00', '+01:00'], ['-08:00', '-07:00']]);
        $from = ForecastCalendar::monthStart($start, -mt_rand(0, 3));
        $query = ['from' => $from.'T00:00:00'.$offsets[0], 'to' => ForecastCalendar::horizonEnd($from, mt_rand(1, 2)).$pick(['T00:00:00', 'T23:59:59']).$offsets[1]];
        $asked[] = $ask($user, '/api/'.$route.'?'.http_build_query([...$query, ...($route === 'cashflow/category' ? ['category_id' => $pick($parentIds)] : [])]), true);
    }
    $asked[] = $ask($user, '/api/dashboard/net-worth-daily-evolution?from='.$start.'+00:00:00.5&to='.$start, true);
    $asked[] = $ask($user, '/api/dashboard/account/'.$drawn['checking']->id.'/balance-evolution?from=1960-01-01&to=1960-02-29', true);
    $worlds[] = ['at' => $now->toIso8601ZuluString(), 'user' => $user->id, 'sql' => $sql, 'calls' => $asked];
    DB::rollBack();
}

echo json_encode($worlds, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR), "\n";

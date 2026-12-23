<?php

use App\Enums\CategoryType;
use App\Mcp\Servers\WhisperMoneyServer;
use App\Mcp\Tools\AggregateTransactions;
use App\Models\Category;
use App\Models\ExchangeRate;
use App\Models\Label;
use App\Models\User;
use App\Services\MonthlySummary\SummaryBuilder;
use App\Services\Widgets\Gateway\DashboardVariables;
use App\Services\Widgets\Gateway\WidgetDataGateway;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\Http;

use function Pest\Laravel\withHeaders;

/*
 * The spending figures beyond the cashflow and budget ones
 * (TransactionShareFiguresTest): by label, by category, the aggregates behind
 * the API, the MCP tool and custom widgets, the monthly summary and the
 * transactions page's analysis drawer. Each weighs a transaction by its own
 * share before its account's.
 */

beforeEach(function () {
    Http::fake();

    $this->user = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $this->actingAs($this->user);
    $this->period = ['from' => now()->startOfMonth()->toDateString(), 'to' => now()->endOfMonth()->toDateString()];
    $this->expense = Category::factory()->create(['user_id' => $this->user->id, 'type' => CategoryType::Expense]);
});

/**
 * One `GET /api/v1` read, with a real token.
 *
 * @param  array<string, mixed>  $query
 * @return array<mixed>
 */
function shareApiRead(User $user, string $path, array $query): array
{
    return withHeaders(apiV1Bearer($user))->getJson('/api/v1'.$path.'?'.http_build_query($query))->assertOk()->json();
}

/**
 * The same read answered by the custom-widget data gateway, over this month.
 *
 * @param  array<string, mixed>  $params
 * @return array<mixed>
 */
function shareWidgetRead(User $user, string $endpoint, array $params): array
{
    $month = new DashboardVariables(CarbonImmutable::now()->startOfMonth(), CarbonImmutable::now()->endOfMonth());
    $result = app(WidgetDataGateway::class)->resolve($user, ['result' => ['endpoint' => 'GET '.$endpoint, 'params' => $params]], $month)['result'];

    expect($result['status'])->toBe(200);

    return $result['body'];
}

test('spending by label weighs a transaction by its own share first', function (int $accountShare, int|float|null $share, int $amount, int $expected) {
    // Each label counts the row's share once, so the total holds it twice.
    $labels = Label::factory()->count(2)->create(['user_id' => $this->user->id]);
    shareRow(shareAccount($this->user, $accountShare), $this->expense, $amount, $share)->labels()->attach($labels);

    $dashboard = $this->get(route('dashboard'), [
        'X-Inertia' => 'true',
        'X-Inertia-Partial-Component' => 'dashboard',
        'X-Inertia-Partial-Data' => 'topLabels',
    ])->assertOk()->json('props.topLabels');

    // A label nothing was spent on drops out of every list.
    expect([
        'dashboard widget' => array_column($dashboard, 'amount'),
        'api' => shareApiRead($this->user, '/analytics/spending-by-label', $this->period)['data']['total'],
        'custom widget' => shareWidgetRead($this->user, '/analytics/spending-by-label', $this->period)['data']['total'],
    ])->toBe([
        'dashboard widget' => $expected === 0 ? [] : [$expected, $expected],
        'api' => 2 * $expected,
        'custom widget' => 2 * $expected,
    ]);
})->with('transaction shares');

test('spending by category weighs a transaction by its own share first', function (int $accountShare, int|float|null $share, int $amount, int $expected) {
    shareRow(shareAccount($this->user, $accountShare), $this->expense, $amount, $share);

    $summary = app(SummaryBuilder::class)->build($this->user, now(), complete: false);

    expect([
        'api' => shareApiRead($this->user, '/analytics/spending-by-category', $this->period)['data']['total'],
        'custom widget' => shareWidgetRead($this->user, '/analytics/spending-by-category', $this->period)['data']['total'],
        'monthly summary category' => $summary['categories']['top'][0]['amount'] ?? 0,
        'monthly summary expense' => $summary['cashflow']['expense'],
    ])->toBe([
        'api' => $expected,
        'custom widget' => $expected,
        'monthly summary category' => $expected,
        'monthly summary expense' => $expected,
    ]);
})->with('transaction shares');

test('transaction aggregates weigh a transaction by its own share first', function (int $accountShare, int|float|null $share, int $amount, int $expected) {
    shareRow(shareAccount($this->user, $accountShare), $this->expense, $amount, $share);
    // A fully owned 10.00 beside it, so each metric weighs per row.
    shareRow(shareAccount($this->user, 100), $this->expense, -1000, null);
    $query = [...$this->period, 'metrics' => ['sum', 'count', 'avg', 'min', 'max']];
    $bucket = [
        'currency' => 'EUR',
        'sum' => -$expected - 1000,
        'count' => 2,
        'avg' => (int) round((-$expected - 1000) / 2),
        'min' => min(-$expected, -1000),
        'max' => max(-$expected, -1000),
    ];

    expect(shareApiRead($this->user, '/analytics/aggregate', $query)['data']['buckets'])->toBe([$bucket])
        ->and(shareWidgetRead($this->user, '/analytics/aggregate', $query)['data']['buckets'])->toBe([$bucket]);

    WhisperMoneyServer::actingAs($this->user)
        ->tool(AggregateTransactions::class, [...$query, 'group_by' => ['month']])
        ->assertOk()
        ->assertSee('"currency":"EUR","sum":'.$bucket['sum'].',"count":2,"avg":'.$bucket['avg'].',"min":'.$bucket['min'].',"max":'.$bucket['max'].',');
})->with('transaction shares');

test('the transactions analysis drawer weighs a transaction by its own share first', function (int $accountShare, int|float|null $share, int $amount, int $expected) {
    shareRow(shareAccount($this->user, $accountShare), $this->expense, $amount, $share);

    $response = $this->getJson(route('api.transactions.analysis', ['date_from' => $this->period['from'], 'date_to' => $this->period['to']]))->assertOk();

    expect($response->json('summary.expense'))->toBe($expected)
        ->and($response->json('by_category.0.amount') ?? 0)->toBe($expected);
})->with('transaction shares');

test('a foreign-currency transaction is converted, then weighed by its own share, the same in SQL and PHP', function () {
    ExchangeRate::factory()->create(['base_currency' => 'eur', 'date' => today()->toDateString(), 'rates' => ['usd' => 1.25]]);
    $dollars = shareAccount($this->user, 50, ['currency_code' => 'USD']);
    // 33.33 USD is 26.664 EUR, rounded to 26.66 before 35.71 % of it, 9.52
    // per row. Two identical rows fold into one SQL group counted twice.
    shareRow($dollars, $this->expense, -3333, 35.71, ['currency_code' => 'USD']);
    shareRow($dollars, $this->expense, -3333, 35.71, ['currency_code' => 'USD']);
    // 100 USD is 80 EUR, half of it the account's share.
    shareRow($dollars, $this->expense, -10000, null, ['currency_code' => 'USD']);
    // 50 USD is 40 EUR, none of it the user's.
    shareRow($dollars, $this->expense, -5000, 0, ['currency_code' => 'USD']);
    $expected = 952 + 952 + 4000;

    $sql = $this->getJson('/api/cashflow/summary?'.http_build_query($this->period))->assertOk()->json('current.expense');
    $topCategories = $this->getJson('/api/dashboard/top-categories?'.http_build_query($this->period))->assertOk()->json('0.amount');
    $php = $this->getJson(route('api.transactions.analysis', ['date_from' => $this->period['from'], 'date_to' => $this->period['to']]))->assertOk()->json('summary.expense');

    expect(['cashflow' => $sql, 'top categories' => $topCategories, 'analysis drawer' => $php])
        ->toBe(['cashflow' => $expected, 'top categories' => $expected, 'analysis drawer' => $expected]);
});

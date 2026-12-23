<?php

use App\Enums\CategoryType;
use App\Models\Account;
use App\Models\Category;
use App\Models\ExchangeRate;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Support\Carbon;

use function Pest\Laravel\actingAs;

beforeEach(function () {
    $this->user = User::factory()->onboarded()->create(['currency_code' => 'EUR']);
    $this->account = Account::factory()->create(['user_id' => $this->user->id]);
    $this->groceries = Category::factory()->create(['user_id' => $this->user->id]);
});

function summaryTransaction(string $date, int $amount, string $currency = 'EUR', array $attributes = []): Transaction
{
    return Transaction::factory()->create([
        'user_id' => test()->user->id,
        'account_id' => test()->account->id,
        'category_id' => test()->groceries->id,
        'transaction_date' => $date,
        'amount' => $amount,
        'currency_code' => $currency,
        ...$attributes,
    ]);
}

/**
 * @return array<string, mixed>
 */
function filterSummaryFor(array $query): array
{
    return actingAs(test()->user)
        ->getJson(route('api.transactions.summary', $query))
        ->assertSuccessful()
        ->json();
}

test('it counts, adds up and averages every transaction the filters match', function () {
    summaryTransaction('2025-11-12', -1500);
    summaryTransaction('2025-11-11', -1000);
    summaryTransaction('2025-10-02', -500);
    summaryTransaction('2025-11-12', -9900, attributes: ['category_id' => null]);

    $summary = filterSummaryFor(['category_ids' => [$this->groceries->id]]);

    expect($summary)
        ->count->toBe(3)
        ->total->toBe(-3000)
        ->average->toBe(-1000)
        ->kind->toBe('expense')
        ->currency->toBe('EUR');
});

test('it adds up only the category types asked for', function () {
    $savings = Category::factory()->create(['user_id' => $this->user->id, 'type' => CategoryType::Savings]);
    $this->groceries->update(['type' => CategoryType::Expense]);

    summaryTransaction('2025-11-12', -1500);
    summaryTransaction('2025-11-11', -4000, attributes: ['category_id' => $savings->id]);
    summaryTransaction('2025-11-10', -9900, attributes: ['category_id' => null]);

    expect(filterSummaryFor(['category_types' => 'savings']))
        ->count->toBe(1)
        ->total->toBe(-4000);
});

test('it covers every matching row, not only the first page', function () {
    foreach (range(1, 12) as $day) {
        summaryTransaction(sprintf('2025-11-%02d', $day), -100);
    }

    expect(filterSummaryFor(['category_ids' => [$this->groceries->id], 'per_page' => 10]))
        ->count->toBe(12)
        ->total->toBe(-1200);
});

test('the kind says whether the matching rows are all expenses, all income or both', function (array $amounts, string $kind) {
    foreach ($amounts as $amount) {
        summaryTransaction('2025-11-12', $amount);
    }

    expect(filterSummaryFor(['category_ids' => [$this->groceries->id]])['kind'])->toBe($kind);
})->with([
    'expenses' => [[-100, -200], 'expense'],
    'income' => [[100, 200], 'income'],
    'both' => [[-100, 200], 'mixed'],
    'nothing' => [[], 'mixed'],
]);

test('a mixed set totals the net figure', function () {
    summaryTransaction('2025-11-12', -1000);
    summaryTransaction('2025-11-13', 4000);

    expect(filterSummaryFor(['category_ids' => [$this->groceries->id]]))
        ->total->toBe(3000)
        ->average->toBe(1500);
});

test('it converts each currency once per day, as the day totals do', function () {
    ExchangeRate::factory()->create([
        'base_currency' => 'eur',
        'date' => '2025-11-12',
        'rates' => ['eur' => 1.0, 'usd' => 3.0],
    ]);
    // Converted one by one, each row rounds to -33 and the total to -99.
    summaryTransaction('2025-11-12', -100, 'USD');
    summaryTransaction('2025-11-12', -100, 'USD');
    summaryTransaction('2025-11-12', -100, 'USD');
    summaryTransaction('2025-11-12', -500);

    expect(filterSummaryFor(['category_ids' => [$this->groceries->id]]))
        ->count->toBe(4)
        ->total->toBe(-600)
        ->average->toBe(-150);
});

test('an amount with no rate leaves the total and the average out', function () {
    ExchangeRate::factory()->create([
        'base_currency' => 'eur',
        'date' => '2025-11-12',
        'rates' => ['eur' => 1.0],
    ]);
    summaryTransaction('2025-11-12', -500);
    summaryTransaction('2025-11-12', -100, 'GBP');

    expect(filterSummaryFor(['category_ids' => [$this->groceries->id]]))
        ->count->toBe(2)
        ->total->toBeNull()
        ->average->toBeNull();
});

test('the trend totals the same filters month by month over the six months the filter ends in', function () {
    summaryTransaction('2025-06-30', -999);
    summaryTransaction('2025-07-01', -100);
    summaryTransaction('2025-09-15', -200);
    summaryTransaction('2025-09-20', -300);
    summaryTransaction('2025-12-31', -400);
    summaryTransaction('2026-01-01', -999);
    summaryTransaction('2025-09-15', -999, attributes: ['category_id' => null]);

    $summary = filterSummaryFor([
        'category_ids' => [$this->groceries->id],
        'date_from' => '2025-12-01',
        'date_to' => '2025-12-31',
    ]);

    expect($summary['count'])->toBe(1)
        ->and($summary['trend'])->toBe([
            ['month' => '2025-07', 'total' => -100],
            ['month' => '2025-08', 'total' => 0],
            ['month' => '2025-09', 'total' => -500],
            ['month' => '2025-10', 'total' => 0],
            ['month' => '2025-11', 'total' => 0],
            ['month' => '2025-12', 'total' => -400],
        ]);
});

test('without an end date the trend ends this month', function () {
    Carbon::setTestNow('2026-03-10');
    summaryTransaction('2026-03-02', -700);

    expect(filterSummaryFor(['category_ids' => [$this->groceries->id]])['trend'])
        ->toHaveCount(6)
        ->sequence(
            fn ($month) => $month->month->toBe('2025-10'),
            fn ($month) => $month->month->toBe('2025-11'),
            fn ($month) => $month->month->toBe('2025-12'),
            fn ($month) => $month->month->toBe('2026-01'),
            fn ($month) => $month->month->toBe('2026-02'),
            fn ($month) => $month->toBe(['month' => '2026-03', 'total' => -700]),
        );
});

test('it leaves out other users transactions', function () {
    summaryTransaction('2025-11-12', -100);
    $stranger = User::factory()->create();
    Transaction::factory()->create([
        'user_id' => $stranger->id,
        'account_id' => Account::factory()->create(['user_id' => $stranger->id])->id,
        'transaction_date' => '2025-11-12',
        'amount' => -99999,
    ]);

    expect(filterSummaryFor(['date_from' => '2025-11-01', 'date_to' => '2025-11-30']))
        ->count->toBe(1)
        ->total->toBe(-100);
});

test('the summary route validates its filters like the list does', function () {
    actingAs($this->user)
        ->getJson(route('api.transactions.summary', ['date_from' => 'yesterday']))
        ->assertUnprocessable();
});

test('the transactions page defers the summary of a filtered list', function () {
    summaryTransaction('2025-11-12', -1500);

    actingAs($this->user)
        ->get(route('transactions.index', ['category_ids' => [$this->groceries->id]]))
        ->assertInertia(fn ($page) => $page
            ->missing('filterSummary')
            ->loadDeferredProps(fn ($reload) => $reload
                ->where('filterSummary.count', 1)
                ->where('filterSummary.total', -1500)
                ->where('filterSummary.kind', 'expense')
            )
        );
});

test('the transactions page has no summary without a filter', function () {
    summaryTransaction('2025-11-12', -1500);

    actingAs($this->user)
        ->get(route('transactions.index'))
        ->assertInertia(fn ($page) => $page->where('filterSummary', null));
});

test('the AI-only toggle alone does not count as a filter to sum up', function () {
    summaryTransaction('2025-11-12', -1500, attributes: ['category_source' => 'ai']);

    actingAs($this->user)
        ->get(route('transactions.index', ['category_source' => 'ai']))
        ->assertInertia(fn ($page) => $page->where('filterSummary', null));
});

test('a range of whole months is compared with as many months just before it', function () {
    summaryTransaction('2026-05-31', -999);
    summaryTransaction('2026-06-01', -1000);
    summaryTransaction('2026-08-31', -2000);
    summaryTransaction('2026-09-10', -4000);
    summaryTransaction('2026-11-30', -2000);
    summaryTransaction('2026-07-15', -999, attributes: ['category_id' => null]);

    $summary = filterSummaryFor([
        'category_ids' => [$this->groceries->id],
        'date_from' => '2026-09-01',
        'date_to' => '2026-11-30',
    ]);

    expect($summary)
        ->count->toBe(2)
        ->total->toBe(-6000)
        ->and($summary['previous'])->toBe([
            'date_from' => '2026-06-01',
            'date_to' => '2026-08-31',
            'months' => 3,
            'days' => 92,
            'count' => 2,
            'total' => -3000,
            'average' => -1500,
        ]);
});

test('any other range is compared with as many days just before it', function () {
    summaryTransaction('2026-11-02', -999);
    summaryTransaction('2026-11-03', -300);
    summaryTransaction('2026-11-09', -100);
    summaryTransaction('2026-11-10', -500);

    expect(filterSummaryFor(['date_from' => '2026-11-10', 'date_to' => '2026-11-16'])['previous'])
        ->date_from->toBe('2026-11-03')
        ->date_to->toBe('2026-11-09')
        ->months->toBeNull()
        ->days->toBe(7)
        ->count->toBe(2)
        ->total->toBe(-400)
        ->average->toBe(-200);
});

test('an empty previous period adds up to zero', function () {
    summaryTransaction('2026-11-10', -500);

    expect(filterSummaryFor(['date_from' => '2026-11-01', 'date_to' => '2026-11-30'])['previous'])
        ->date_from->toBe('2026-10-01')
        ->months->toBe(1)
        ->count->toBe(0)
        ->total->toBe(0)
        ->average->toBe(0);
});

test('without both ends of a date range there is no previous period', function (array $query) {
    summaryTransaction('2026-11-10', -500);

    expect(filterSummaryFor($query)['previous'])->toBeNull();
})->with([
    'no dates' => [['search' => 'coffee']],
    'only a start' => [['date_from' => '2026-11-01']],
    'only an end' => [['date_to' => '2026-11-30']],
]);

test('the transactions page sends the previous period with a date range', function () {
    summaryTransaction('2026-10-12', -700);
    summaryTransaction('2026-11-12', -1500);

    actingAs($this->user)
        ->get(route('transactions.index', ['date_from' => '2026-11-01', 'date_to' => '2026-11-30']))
        ->assertInertia(fn ($page) => $page
            ->loadDeferredProps(fn ($reload) => $reload
                ->where('filterSummary.total', -1500)
                ->where('filterSummary.previous.total', -700)
                ->where('filterSummary.previous.date_from', '2026-10-01')
            )
        );
});

describe('the user share', function () {
    /**
     * The analysis drawer's spending total for the same filters, as the
     * summary card's total reads it (expenses are negative there).
     */
    function analysisSpendingFor(array $query): int
    {
        return -actingAs(test()->user)
            ->getJson(route('api.transactions.analysis', $query))
            ->assertSuccessful()
            ->json('summary.expense');
    }

    test('the summary adds up each transaction share, as the analysis drawer does', function () {
        $this->groceries->update(['type' => CategoryType::Expense]);

        summaryTransaction('2025-11-12', -2536, attributes: ['ownership_percentage' => 50]);
        summaryTransaction('2025-11-12', -1910);

        $query = ['category_ids' => [$this->groceries->id]];

        expect(filterSummaryFor($query))
            ->count->toBe(2)
            ->total->toBe(-3178)
            ->average->toBe(-1589)
            ->kind->toBe('expense')
            ->and(analysisSpendingFor($query))->toBe(-3178);
    });

    test('an account share counts when the transaction has none of its own, a zero share counts nothing', function () {
        $this->groceries->update(['type' => CategoryType::Expense]);
        $sharedAccount = Account::factory()->create(['user_id' => $this->user->id, 'ownership_percentage' => 50]);

        summaryTransaction('2025-11-12', -1000, attributes: ['account_id' => $sharedAccount->id]);
        summaryTransaction('2025-11-12', -3000, attributes: ['account_id' => $sharedAccount->id, 'ownership_percentage' => 100]);
        summaryTransaction('2025-11-11', -4000, attributes: ['ownership_percentage' => 0]);
        summaryTransaction('2025-11-11', -600, attributes: ['ownership_percentage' => null]);

        $query = ['category_ids' => [$this->groceries->id]];

        expect(filterSummaryFor($query))
            ->count->toBe(4)
            ->total->toBe(-500 - 3000 - 0 - 600)
            ->average->toBe(-1025)
            ->kind->toBe('expense')
            ->and(analysisSpendingFor($query))->toBe(-4100);
    });

    test('a share in another currency agrees with the analysis drawer', function () {
        $this->groceries->update(['type' => CategoryType::Expense]);
        ExchangeRate::factory()->create([
            'base_currency' => 'eur',
            'date' => '2025-11-12',
            'rates' => ['eur' => 1.0, 'usd' => 2.0],
        ]);

        summaryTransaction('2025-11-12', -8000, 'USD', ['ownership_percentage' => 50]);
        summaryTransaction('2025-11-12', -2536, attributes: ['ownership_percentage' => 50]);

        $query = ['category_ids' => [$this->groceries->id]];

        expect(filterSummaryFor($query))
            ->total->toBe(-2000 - 1268)
            ->and(analysisSpendingFor($query))->toBe(-3268);
    });

    test('the trend and the previous period add up shares too', function () {
        summaryTransaction('2025-10-15', -2000, attributes: ['ownership_percentage' => 25]);
        summaryTransaction('2025-11-15', -4000, attributes: ['ownership_percentage' => 50]);

        $summary = filterSummaryFor([
            'category_ids' => [$this->groceries->id],
            'date_from' => '2025-11-01',
            'date_to' => '2025-11-30',
        ]);

        expect($summary['total'])->toBe(-2000)
            ->and($summary['previous']['total'])->toBe(-500)
            ->and(collect($summary['trend'])->pluck('total', 'month')->only(['2025-10', '2025-11'])->all())
            ->toBe(['2025-10' => -500, '2025-11' => -2000]);
    });
});

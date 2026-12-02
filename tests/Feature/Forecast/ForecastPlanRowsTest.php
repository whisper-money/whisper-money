<?php

use App\Enums\AccountType;
use App\Enums\ForecastEstimateKind;
use App\Enums\ForecastFrequency;
use App\Models\Account;
use App\Models\ForecastEstimateAdjustment;
use App\Models\ForecastItem;
use App\Models\User;
use App\Services\Forecast\ForecastPlanBuilder;
use App\Services\Forecast\ForecastPlanRows;

const PLAN_ROWS_START = '2026-11-10';
const PLAN_ROWS_MONTHS = ['2026-11', '2026-12', '2027-01', '2027-02'];

/**
 * The income groups of the plan rows, keyed by group key.
 *
 * @return array<string, array<string, mixed>>
 */
function incomeGroups(User $user, Account $account, bool $allAccounts = false): array
{
    $plan = app(ForecastPlanBuilder::class)->build($user, $user->current_space_id, horizonMonths: count(PLAN_ROWS_MONTHS), startDate: PLAN_ROWS_START);
    $rows = app(ForecastPlanRows::class);
    $built = $allAccounts ? $rows->buildAll($user, $plan, PLAN_ROWS_MONTHS) : $rows->build($user, $plan, $account, PLAN_ROWS_MONTHS);

    return collect($built['income'])->keyBy('key')->all();
}

beforeEach(function () {
    $this->user = User::factory()->create(['currency_code' => 'EUR']);
    $this->account = Account::factory()->create(['type' => AccountType::Checking, 'user_id' => $this->user->id, 'currency_code' => 'EUR']);
    $this->freelance = forecastIncomeCategory($this->user, name: 'Freelance');

    foreach (['2026-08-15', '2026-09-15', '2026-10-15'] as $date) {
        forecastCharge($this->account, $date, 50000, 'CLIENT INVOICE', $this->freelance);
    }

    $this->zeroFreelance = fn (string $startsOn, ?string $endsOn = null): ForecastEstimateAdjustment => ForecastEstimateAdjustment::factory()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'category_id' => $this->freelance->id,
        'kind' => ForecastEstimateKind::Income,
        'starts_on' => $startsOn,
        'ends_on' => $endsOn,
        'amount' => 0,
    ]);
});

it('removes a category the user set to zero in every month shown', function () {
    expect(incomeGroups($this->user, $this->account))->toHaveKey($this->freelance->id);

    ($this->zeroFreelance)('2026-11-01');

    expect(incomeGroups($this->user, $this->account))->not->toHaveKey($this->freelance->id)
        ->and(incomeGroups($this->user, $this->account, allAccounts: true))->not->toHaveKey($this->freelance->id)
        ->and(ForecastEstimateAdjustment::query()->where('category_id', $this->freelance->id)->exists())->toBeTrue();
});

it('keeps a category set to zero for only one month, showing that month as zero', function () {
    ($this->zeroFreelance)('2026-12-01', '2026-12-31');

    $estimate = incomeGroups($this->user, $this->account)[$this->freelance->id]['estimate'];

    expect($estimate['basis'])->toBe('adjustment')
        ->and($estimate['amounts'])->toBe(['2026-12' => 0, '2027-01' => 50000, '2027-02' => 50000]);
});

it('keeps a category set to zero while it has lines of its own', function () {
    ($this->zeroFreelance)('2026-11-01');
    ForecastItem::factory()->amount(80000)->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'category_id' => $this->freelance->id,
        'frequency' => ForecastFrequency::Monthly,
        'anchor_date' => '2026-11-20',
    ]);

    $group = incomeGroups($this->user, $this->account)[$this->freelance->id];

    expect($group['items'])->toHaveCount(1)
        ->and($group['estimate']['amounts'])->toBe(['2026-12' => 0, '2027-01' => 0, '2027-02' => 0]);
});

it('keeps a category set to zero when money already moved on it this month', function () {
    forecastCharge($this->account, '2026-11-05', 20000, 'CLIENT INVOICE', $this->freelance);
    ($this->zeroFreelance)('2026-11-01');

    $estimate = incomeGroups($this->user, $this->account)[$this->freelance->id]['estimate'];

    expect($estimate['current'])->toBe(['spent' => 20000, 'planned' => 0, 'left' => 0]);
});

it('removes "Other income" once the user set it to zero', function () {
    foreach (['2026-08-20', '2026-09-20', '2026-10-20'] as $date) {
        forecastCharge($this->account, $date, 10000, 'BIZUM RECIBIDO');
    }

    expect(incomeGroups($this->user, $this->account))->toHaveKey('other');

    ForecastEstimateAdjustment::factory()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'category_id' => null,
        'kind' => ForecastEstimateKind::Income,
        'starts_on' => '2026-11-01',
        'amount' => 0,
    ]);

    expect(incomeGroups($this->user, $this->account))->not->toHaveKey('other');
});

it('removes a spend category the user set to zero', function () {
    $hobbies = forecastExpenseCategory($this->user, name: 'Hobbies');
    foreach (['2026-08-05', '2026-09-05', '2026-10-05'] as $date) {
        forecastCharge($this->account, $date, -9000, 'BOARD GAMES', $hobbies);
    }
    $expenseGroups = function (): array {
        $plan = app(ForecastPlanBuilder::class)->build($this->user, $this->user->current_space_id, horizonMonths: count(PLAN_ROWS_MONTHS), startDate: PLAN_ROWS_START);

        return collect(app(ForecastPlanRows::class)->build($this->user, $plan, $this->account, PLAN_ROWS_MONTHS)['expenses'])->keyBy('key')->all();
    };

    expect($expenseGroups())->toHaveKey($hobbies->id);

    ForecastEstimateAdjustment::factory()->create([
        'user_id' => $this->user->id,
        'account_id' => $this->account->id,
        'category_id' => $hobbies->id,
        'kind' => ForecastEstimateKind::Expense,
        'starts_on' => '2026-11-01',
        'amount' => 0,
    ]);

    expect($expenseGroups())->not->toHaveKey($hobbies->id);
});

it('keeps the category in the all-accounts view while another account still estimates it', function () {
    $savings = Account::factory()->create(['type' => AccountType::Checking, 'user_id' => $this->user->id, 'currency_code' => 'EUR']);
    foreach (['2026-08-15', '2026-09-15', '2026-10-15'] as $date) {
        forecastCharge($savings, $date, 30000, 'CLIENT INVOICE', $this->freelance);
    }
    ($this->zeroFreelance)('2026-11-01');

    $estimates = incomeGroups($this->user, $this->account, allAccounts: true)[$this->freelance->id]['estimates'];

    expect($estimates)->toHaveCount(1)
        ->and($estimates[0]['accountId'])->toBe($savings->id);
});

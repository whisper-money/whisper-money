<?php

use App\Models\User;
use Illuminate\Support\Str;
use Inertia\Testing\AssertableInertia;

test('guests are redirected to registration', function () {
    $this->get(route('cashflow'))->assertRedirect(route('register'));
});

test('the period query params are sanitized into page props', function (array $query, ?string $expectedPeriod, string $expectedPeriodType) {
    $this->actingAs(User::factory()->onboarded()->create());

    $this->get(route('cashflow', $query))
        ->assertOk()
        ->assertInertia(
            fn (AssertableInertia $page) => $page
                ->component('cashflow/index')
                ->where('period', $expectedPeriod)
                ->where('periodType', $expectedPeriodType)
        );
})->with([
    'no query param' => [[], null, 'month'],
    'valid month' => [['period' => '2025-03'], '2025-03', 'month'],
    'valid quarter' => [['period_type' => 'quarter', 'period' => '2025-Q3'], '2025-Q3', 'quarter'],
    'valid year' => [['period_type' => 'year', 'period' => '2025'], '2025', 'year'],
    'invalid period' => [['period' => 'not-a-date'], null, 'month'],
    'malformed month format' => [['period' => '2025-3'], null, 'month'],
    'period not matching the period type' => [['period_type' => 'quarter', 'period' => '2025-03'], null, 'quarter'],
]);

test('a custom range is read from the query, and dropped when it is not a real range', function (array $query, string $expectedPeriodType, ?string $expectedFrom, ?string $expectedTo) {
    $this->actingAs(User::factory()->onboarded()->create());

    $this->get(route('cashflow', $query))
        ->assertOk()
        ->assertInertia(
            fn (AssertableInertia $page) => $page
                ->where('periodType', $expectedPeriodType)
                ->where('from', $expectedFrom)
                ->where('to', $expectedTo)
        );
})->with([
    'valid range' => [['period_type' => 'custom', 'from' => '2026-09-01', 'to' => '2026-11-30'], 'custom', '2026-09-01', '2026-11-30'],
    'one day' => [['period_type' => 'custom', 'from' => '2026-09-01', 'to' => '2026-09-01'], 'custom', '2026-09-01', '2026-09-01'],
    'backwards' => [['period_type' => 'custom', 'from' => '2026-11-30', 'to' => '2026-09-01'], 'month', null, null],
    'not a real date' => [['period_type' => 'custom', 'from' => '2026-02-31', 'to' => '2026-03-31'], 'month', null, null],
    'missing end' => [['period_type' => 'custom', 'from' => '2026-09-01'], 'month', null, null],
    'longer than ten years' => [['period_type' => 'custom', 'from' => '2000-01-01', 'to' => '2026-01-01'], 'month', null, null],
    'range without the custom type' => [['from' => '2026-09-01', 'to' => '2026-11-30'], 'month', null, null],
]);

test('the comparison and the isolated category are read from the query', function () {
    $this->actingAs(User::factory()->onboarded()->create());
    $categoryId = (string) Str::uuid();

    $this->get(route('cashflow', ['compare' => 1, 'category' => $categoryId]))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page->where('compare', true)->where('category', $categoryId));

    $this->get(route('cashflow', ['category' => $categoryId]))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page->where('compare', false)->where('category', null));

    $this->get(route('cashflow', ['compare' => 1, 'category' => 'not-a-uuid']))
        ->assertOk()
        ->assertInertia(fn (AssertableInertia $page) => $page->where('compare', true)->where('category', null));
});

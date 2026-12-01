<?php

use App\Services\Demo\DemoTransactionsProvider;
use App\Services\Demo\PressDataset;

dataset('seeded template sets', [
    'demo account' => [fn (): ?array => null],
    'press account' => [fn (): array => PressDataset::get()['transaction_templates']],
]);

dataset('reset moments', [
    // Before any generated time of day (they start at 08:00), the case that
    // used to leave the month in progress empty.
    'first day of the month, early morning' => ['2026-12-01 03:00:00'],
    'first day of the month, late evening' => ['2026-12-01 23:30:00'],
    'mid-month' => ['2026-12-15 10:00:00'],
]);

test('the month in progress always has transactions, ending today at the latest', function (Closure $templates, string $moment) {
    $this->travelTo($moment);

    $transactions = app(DemoTransactionsProvider::class)->getTransactions($templates());
    $dates = array_column($transactions, 'transaction_date');

    expect($dates)->not->toBeEmpty()
        ->and(max($dates))->toBeLessThanOrEqual(now()->toDateString())
        ->and(min($dates))->toBeGreaterThanOrEqual(now()->subMonthsNoOverflow(12)->toDateString())
        ->and(array_filter($dates, fn (string $date): bool => $date >= now()->startOfMonth()->toDateString()))
        ->not->toBeEmpty();
})->with('seeded template sets')->with('reset moments');

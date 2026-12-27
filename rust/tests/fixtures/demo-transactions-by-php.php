<?php

/*
 * What PHP's seeded-account data and `DemoTransactionsProvider` give, for
 * `rust/src/services/demo/tests.rs`.
 *
 * Records the three datasets the reset seeds from (the demo, the reviewer's and the press
 * account's), and then, over random seeds and random days (month ends, leap days, the 1st, any
 * time of day), the transactions the provider generates from each dataset's templates after
 * `mt_srand($seed)`. The Rust port draws from the same Mersenne Twister, so it must generate the
 * same transactions, in the same order. A year of them is a few thousand rows, so each case keeps
 * their count, the SHA-256 of all of them (one `description|date|amount|category|account` line
 * each) and the first and last few to show where a difference starts.
 *
 * Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/demo-transactions-by-php.php > rust/tests/fixtures/demo-transactions-by-php.json
 */

use App\Console\Commands\ResetDemoAccountCommand;
use App\Services\Demo\DemoTransactionsProvider;
use App\Services\Demo\PressDataset;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

const CASES = 120;

$provider = app(DemoTransactionsProvider::class);
$command = app(ResetDemoAccountCommand::class);
$private = fn (string $method): array => (new ReflectionMethod($command, $method))->invoke($command);
$datasets = [
    'demo' => $private('demoDataset'),
    'review' => $private('reviewDataset'),
    'press' => PressDataset::get(),
];
foreach ($datasets as $name => $dataset) {
    $datasets[$name]['transaction_templates'] ??= $provider->templates();
}

mt_srand(20261220);
$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$days = fn (): array => [
    [mt_rand(2024, 2028), mt_rand(1, 12), mt_rand(1, 28)],
    [mt_rand(2024, 2028), mt_rand(1, 12), 1],
    [mt_rand(2024, 2028), $pick([1, 3, 5, 7, 8, 10, 12]), 31],
    [mt_rand(2024, 2028), $pick([4, 6, 9, 11]), 30],
    [$pick([2024, 2028]), 2, 29],
    [$pick([2025, 2026, 2027]), 2, 28],
    [mt_rand(2024, 2028), 3, $pick([29, 30, 31])],
];

$cases = [];
for ($case = 0; $case < CASES; $case++) {
    $seed = mt_rand(0, 2 ** 31 - 1);
    [$year, $month, $day] = $pick($days());
    $now = Carbon::create($year, $month, $day, $pick([0, 3, mt_rand(0, 23), 20, 23]), mt_rand(0, 59), mt_rand(0, 59), 'UTC');
    $dataset = $pick(array_keys($datasets));

    Carbon::setTestNow($now);
    CarbonImmutable::setTestNow($now);
    mt_srand($seed);
    $transactions = $provider->getTransactions($datasets[$dataset]['transaction_templates'], $datasets[$dataset]['currency']);
    $after = mt_rand();
    $lines = array_map(fn (array $transaction): string => implode('|', [
        $transaction['description'],
        $transaction['transaction_date'],
        $transaction['amount'],
        $transaction['category_name'],
        $transaction['account_name'] ?? '',
    ])."\n", $transactions);
    mt_srand(20261220 + $case + 1);

    $cases[] = [
        'seed' => $seed,
        'now' => $now->format('Y-m-d H:i:s'),
        'dataset' => $dataset,
        // The draw after the last one: the port used up exactly as many.
        'next_draw' => $after,
        'count' => count($lines),
        'sha256' => hash('sha256', implode('', $lines)),
        'first' => array_slice($lines, 0, 5),
        'last' => array_slice($lines, -5),
    ];
}

echo json_encode(['datasets' => $datasets, 'cases' => $cases], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION), "\n";

<?php

/*
 * Random conversions as PHP computes them, for `conversions_match_the_ones_php_computes` in
 * `rust/tests/exchange_rates.rs`: the arithmetic of `ExchangeRateService::convertOrNull()`
 * (`App\Support\Money`) over random rates, some missing or 0. Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/conversions-by-php.php > rust/tests/fixtures/conversions-by-php.json
 */

use App\Support\Money;
use Illuminate\Contracts\Console\Kernel;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261210);
$codes = ['eur', 'usd', 'jpy', 'kwd', 'btc', 'cop', 'clp', 'gbp', 'pkr', 'ars'];
$rand = fn (float $min, float $max): float => $min + (mt_rand() / mt_getrandmax()) * ($max - $min);
$rates = [];
foreach ($codes as $base) {
    foreach ($codes as $code) {
        $roll = mt_rand(0, 19);
        if ($roll === 0) {
            continue; // a missing rate
        }
        $rates[$base][$code] = $roll === 1 ? 0 : round(10 ** $rand(-6, 5), mt_rand(2, 12));
    }
}
$amounts = fn (): int => match (mt_rand(0, 5)) {
    0 => 0,
    1 => mt_rand(-1000, 1000),
    2 => mt_rand(-100_000_000, 100_000_000),
    3 => mt_rand(1, 9) * 10 ** mt_rand(0, 12),
    default => mt_rand(-10_000_000_000, 10_000_000_000),
};
$cases = [];
for ($i = 0; $i < 400; $i++) {
    $from = $codes[array_rand($codes)];
    $to = $codes[array_rand($codes)];
    $amount = $amounts();
    if ($from === $to) {
        $expected = $amount;
    } elseif (empty($rates[$to][$from])) {
        $expected = null;
    } else {
        try {
            $expected = Money::toMinor(Money::toMajor($amount, $from) / $rates[$to][$from], $to);
        } catch (ErrorException) {
            // Beyond an int: no real amount gets there.
            $i--;

            continue;
        }
    }
    $cases[] = ['from' => strtoupper($from), 'to' => strtoupper($to), 'amount' => $amount, 'expected' => $expected];
}
echo json_encode(['rates' => $rates, 'cases' => $cases], JSON_PRETTY_PRINT | JSON_PRESERVE_ZERO_FRACTION), "\n";

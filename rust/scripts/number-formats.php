<?php

/*
 * Writes rust/src/support/number_formats.json: how ICU writes numbers and amounts in every locale
 * the app formats in, read off PHP's own `Money::formatIn()` and `NumberFormatter`. Rust has no
 * ICU, so `support::number_format` reads this table instead. Rerun after the PHP app's ICU, its
 * locales or its currencies change:
 *
 *     php rust/scripts/number-formats.php
 */

use App\Support\Money;
use Illuminate\Contracts\Console\Kernel;

require __DIR__.'/../../vendor/autoload.php';
$app = require __DIR__.'/../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

$locales = [...config('format_locales.options'), 'en', 'es', 'fr'];
$currencies = array_column(config('currencies.options'), 'code');

/**
 * The text before the first digit, the digits and what sits between them, and the text after.
 *
 * @return array{0: string, 1: string, 2: string}
 */
function parts(string $formatted): array
{
    preg_match('/^(\P{Nd}*)(\p{Nd}(?:.*\p{Nd})?)(\P{Nd}*)$/u', $formatted, $parts);

    return [$parts[1], $parts[2], $parts[3]];
}

/**
 * The separators and group sizes of a number written from 1234567.891.
 *
 * @return array{group: string, decimal: string, primary: int, secondary: int, zero: string}
 */
function symbols(string $body): array
{
    preg_match_all('/\P{Nd}+/u', $body, $separators);
    $separators = $separators[0];
    $decimal = array_pop($separators);
    $runs = preg_split('/\P{Nd}+/u', $body);
    array_pop($runs);
    $primary = mb_strlen(end($runs));

    return [
        'group' => $separators[0] ?? '',
        'decimal' => $decimal,
        'primary' => $primary,
        'secondary' => count($runs) > 2 ? mb_strlen($runs[count($runs) - 2]) : $primary,
        'zero' => mb_substr($body, -1),
    ];
}

$table = [];

foreach ($locales as $locale) {
    $decimal = new NumberFormatter($locale, NumberFormatter::DECIMAL);
    $decimal->setAttribute(NumberFormatter::MIN_FRACTION_DIGITS, 3);
    $decimal->setAttribute(NumberFormatter::MAX_FRACTION_DIGITS, 3);
    $plain = new NumberFormatter($locale, NumberFormatter::DECIMAL);

    $money = [
        ...symbols(parts(Money::formatIn(1234567890, 'EUR', $locale, 3))[1]),
        'groups_four_digits' => mb_strlen(parts(Money::formatIn(123400, 'EUR', $locale, 0))[1]) > 4,
        'affixes' => [],
    ];

    foreach ($currencies as $currency) {
        [$prefix, , $suffix] = parts(Money::formatIn(123456, $currency, $locale, 2));
        [$negativePrefix, , $negativeSuffix] = parts(Money::formatIn(-123456, $currency, $locale, 2));
        $money['affixes'][$currency] = [$prefix, $suffix, $negativePrefix, $negativeSuffix];
    }

    $table[$locale] = [
        'number' => [
            ...symbols(parts($decimal->format(1234567.890))[1]),
            'minus' => parts($plain->format(-5))[0],
            'groups_four_digits' => mb_strlen(parts($plain->format(1234))[1]) > 4,
        ],
        'money' => $money,
    ];
}

file_put_contents(
    __DIR__.'/../src/support/number_formats.json',
    json_encode(['icu' => INTL_ICU_VERSION, 'locales' => $table], JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE)."\n",
);

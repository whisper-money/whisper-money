<?php

/*
 * How PHP reads date strings, for `php_time_parity.rs`: for each string, what `date_parse()`
 * reports, whether `strtotime()` reads it, whether Laravel's `date` rule and `StorableDate` take
 * it, the day `createFromFormat('!Y-m-d')` reads, and for the ones `date` takes, what
 * `Carbon::parse()` makes of it, what a `date` cast stores and the timestamp the date comparison
 * rules compare. The strings are a hand-picked list of formats, relative phrases, times and
 * zones, then random mixes of them. Time is frozen with
 * `Carbon::setTestNow()`, as the API's tests do. Regenerate from the repository root:
 *
 *     APP_ENV=testing php rust/tests/fixtures/php-time-by-php.php \
 *         > rust/tests/fixtures/php-time-by-php.json
 */

use App\Models\LoanDetail;
use App\Rules\StorableDate;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Validator;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261219);
$now = '2026-12-19 15:42:07.250000';
Carbon::setTestNow($now);

$dates = [
    '2026-03-04', '2026-3-4', '03/04/2026', '4.3.2026', '04-03-2026', '20260304', '2026/03/04',
    '2026/3/4', 'March 4, 2026', '4 March 2026', 'Mar 4 2026', '4th March 2026', 'March 4th, 2026',
    '2026W10', '2026-W10-3', '2026W103', '2026.063', '2026-063', '4-Mar-2026', 'Mar-04-2026',
    '2026-Mar-04', '1999-12-31', '0099-01-01', '99-01-01', '262004-08-10', '2026-02-30',
    '2026-13-01', '2026-02-29', '2024-02-29', '2024-2-29', '12/31/99', '1/2/3', '4.3.26', '04.03.26',
    '@1700000000', '@-86400', '@1700000000.25', '@0', '10 September 2026', 'Sep 10, 2026',
    'sept 10 2026', 'SEPTEMBER 10 2026', 'first monday of january 2027', 'last day of february 2028',
    'last friday of next month', 'January 2026', '2026 January', 'Jan 2026', 'Jan 5', '5 Jan',
    'XII 25 2026', '25 XII 2026', '1900-01-01', '1899-12-31', '9999-12-31', '10000-01-01',
    '+10000-01-01', '-2026-01-01', '2026-00-10', '2026-01-00', '2026-1-32', '0000-00-00',
    '1970-01-01', '2026', '202603', '2026-03', '2026-3', '3/4', '31.12.2026', '31-12-2026',
    '2026-12-31T23:59:59', '20261231T235959', '2026:12:31 23:59:59', '2026-12-31t10:00',
];
$relatives = [
    'tomorrow', 'yesterday', 'today', 'now', 'noon', 'midnight', '+1 week', '-3 days', '+1 day',
    'last day of next month', 'first day of this month', 'first day of', 'next monday',
    'last friday', '1 week ago', '+2 weekdays', '-2 weekdays', '3 months', '+1 year 2 months',
    'this week', 'next week', 'last week', 'monday next week', '+1 day +2 hours', '2 fortnights',
    'next month', 'last year', 'third tuesday of', 'sunday', 'sat', 'weekday', '+90 minutes',
    '-1 month', '+12 hours', '+1000 days', 'back of 7pm', 'front of 7', '+5 sec', '-1 year ago',
    'previous day', 'this sunday', 'next sat', '+0 days', 'twelfth month',
];
$times = [
    '10:00', '10:00:00', '10am', '10:30 pm', '10:30pm', 'T10', 't10:00', '23:59:59.999', '1030',
    '10.30', '00:00', '24:00', '12am', '12 pm', '7:05:09 a.m.', '23:59:60', '10:61', '25:00',
    '10:00:00.123456', '153045',
];
$zones = [
    'UTC', 'Z', '+02:00', '-0530', '+14', '-12:00', 'Europe/Madrid', 'CET', 'CEST', 'EST', 'PST',
    'GMT+1', 'GMT-05:30', 'America/Argentina/Buenos_Aires', 'Asia/Kolkata', 'Mars/Phobos', 'XYZ',
    '(UTC)', 'utc', 'europe/madrid', '+1:30', '+123456',
];
$others = [
    'foo', '2026-01-05 foo', ' 2026-01-05 ', '2026--01-05', '12345', '1.5e3', '-5',
    '0', '1', 'true', '2026-01-05 2026-01-06', '10:00 11:00', 'x', ',', '.', '2026-01-05,',
    "2026-01-05\n", "\t2026-01-05", '2026-01-05 ago', 'ago', 'Mon, 05 Jan 2026 10:00:00 GMT',
    '05/Jan/2026:10:00:00 +0100', '2026-01-05T10:00:00Z', '2026-01-05T10:00:00+02:00',
    '2026-01-05T10:00:00.5Z', '2026-01-05 10:00:00 Europe/Madrid', '2026-01-05 23:30 America/New_York',
    '2026-01-05 10:00 CEST', '2026-03-29 02:30 Europe/Madrid', '2026-10-25 02:30 Europe/Madrid',
    '20260105', '1700000000', '17000000000000', '170000000000000', '2026-01-05 +1 day',
    '2026-01-31 +1 month', '2026-01-31 last day of next month', '2026-01-05 next monday',
    'tomorrow 2026-01-05', 'noon 2026-01-05', '2026-01-05 noon', 'midnight 2026-01-05',
    '2026-01-05 10:00 +1 hour', '2026-01-05 23:00 +2 hours', '2026-01-05 -1 week',
    '2026-12-31 +1 weekday', '2026-01-03 +1 weekdays', '2026-01-05 first day of',
    '2026-01-05 2 days ago', '+1 day 2026-01-05', '2026-01-05T10:00:00Z +1 day',
    '2026-01-05 10:00 Europe/Madrid +1 day', '@1700000000 +1 day', '@1700000000 UTC',
    '2026-01-05 UTC UTC', '2026-01-05 UTC UTC UTC', '10am 2026-01-05', '2026-01-05 10am',
    "2026-01-05\u{00A0}10:00", '2026-01-05 10:00:00.1234567', '262004-08-10 +1 day',
    '0001-01-01', '9999-12-31 +1 day', '1899-12-31 +1 day', 'last day of february 2026',
    'first sat of july 2026', '2026-07-01 last sat of', 'next year 2026-01-05', '26-3-1', '1-1-1',
    '0-0-0', '999-1-1', '2026-13-45', '9999-12-32', '02026-03-01', '2026-03-001', '2026- 3-1',
    '1 January 2026 noon', 'Jan 1 2026 12:30 pm', 'Jan 1 12:30', 'Jan 1 12:30 2026', '2026 Jan 1',
];

$pick = fn (array $from): string => $from[mt_rand(0, count($from) - 1)];
$mixed = [];
for ($i = 0; $i < 1500; $i++) {
    $pieces = [];
    if (mt_rand(0, 9) < 8) {
        $pieces[] = $pick($dates);
    }
    if (mt_rand(0, 9) < 4) {
        $pieces[] = $pick($times);
    }
    if (mt_rand(0, 9) < 4) {
        $pieces[] = $pick($relatives);
    }
    if (mt_rand(0, 9) < 3) {
        $pieces[] = $pick($zones);
    }
    shuffle($pieces);
    $separator = $pick([' ', ' ', ' ', ', ', 'T', '  ', "\t"]);
    $text = implode($separator, $pieces);
    $text = match (mt_rand(0, 9)) {
        0 => strtoupper($text),
        1 => strtolower($text),
        2 => ' '.$text.' ',
        default => $text,
    };
    $mixed[] = $text;
}
$random = [];
for ($i = 0; $i < 300; $i++) {
    $random[] = substr(str_shuffle('0123456789-/.: +TZtam'), 0, mt_rand(1, 14));
}

// Blank strings never reach a rule: the validator skips them and the API reads them as null.
$strings = array_values(array_filter(
    array_unique([...$dates, ...$relatives, ...$times, ...$zones, ...$others, ...$mixed, ...$random]),
    fn (string $text): bool => trim($text) !== '',
));

$moment = fn (?DateTimeInterface $date): ?string => $date?->format('Y-m-d H:i:s.u P');
$cases = [];
foreach ($strings as $text) {
    $parsed = date_parse($text);
    $isDate = Validator::make(['value' => $text], ['value' => 'date'])->passes();
    $case = [
        'text' => $text,
        'date_parse' => [
            'year' => $parsed['year'],
            'month' => $parsed['month'],
            'day' => $parsed['day'],
            'hour' => $parsed['hour'],
            'minute' => $parsed['minute'],
            'second' => $parsed['second'],
            'error_count' => $parsed['error_count'],
            'warning_count' => $parsed['warning_count'],
        ],
        'strtotime' => strtotime($text) !== false,
        'date' => $isDate,
        'storable' => Validator::make(['value' => $text], ['value' => [new StorableDate]])->passes(),
        'ymd' => ($ymd = DateTimeImmutable::createFromFormat('!Y-m-d', $text)) ? $ymd->format('Y-m-d') : null,
    ];
    if ($isDate) {
        try {
            $case['carbon'] = $moment(Carbon::parse($text));
        } catch (Throwable) {
            $case['carbon'] = null;
        }
        try {
            $case['cast'] = (new LoanDetail)->setAttribute('start_date', $text)->getAttributes()['start_date'];
        } catch (Throwable) {
            $case['cast'] = null;
        }
        $case['after_1900'] = Validator::make(['value' => $text], ['value' => 'after_or_equal:1900-01-01'])->passes();
        $case['until_today'] = Validator::make(['value' => $text], ['value' => 'before_or_equal:today'])->passes();
    }
    $cases[] = $case;
}

echo json_encode(['now' => $now, 'cases' => $cases], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_INVALID_UTF8_SUBSTITUTE), "\n";

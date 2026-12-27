<?php

/*
 * The day MySQL stores for strings written into a `DATE` column, for `mysql_date_parity.rs`: the
 * PHP app keeps the dates of a new transaction, balance or property as sent, so MySQL reads them.
 * Each string is inserted, in the strict SQL mode Laravel connects with, into a scratch table, and
 * the stored day or the refusal is recorded. The strings are the ones `php-time-by-php.json`
 * holds plus random runs of digits, separators, `T`, fractions and displacements. Regenerate from
 * the repository root, against the MySQL the app uses:
 *
 *     php rust/tests/fixtures/mysql-dates-by-mysql.php > rust/tests/fixtures/mysql-dates-by-mysql.json
 */

mt_srand(20261219);
$pdo = new PDO('mysql:host=127.0.0.1;port=3306', 'root', 'password', [PDO::ATTR_ERRMODE => PDO::ERRMODE_EXCEPTION]);
$pdo->exec("SET SESSION sql_mode = 'ONLY_FULL_GROUP_BY,STRICT_TRANS_TABLES,NO_ZERO_IN_DATE,NO_ZERO_DATE,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION', time_zone = '+00:00'");
$pdo->exec('CREATE DATABASE IF NOT EXISTS mysql_dates_fixture');
$pdo->exec('USE mysql_dates_fixture');
$pdo->exec('CREATE TEMPORARY TABLE dates (d DATE)');

$strings = array_column(json_decode(file_get_contents(__DIR__.'/php-time-by-php.json'), true)['cases'], 'text');
$pick = fn (array $from): string => $from[mt_rand(0, count($from) - 1)];
$digits = fn (int $length): string => implode('', array_map(fn () => (string) mt_rand(0, 9), range(1, $length)));
for ($i = 0; $i < 1500; $i++) {
    $year = $pick([$digits(4), $digits(2), $digits(1), $digits(3), '2026', '1900', '1969', '1970', '3001', '9999', '0000', '0001', '99', '69', '70']);
    $month = $pick([(string) mt_rand(0, 13), sprintf('%02d', mt_rand(0, 12)), '02', '2']);
    $day = $pick([(string) mt_rand(0, 32), sprintf('%02d', mt_rand(1, 31)), '29', '30', '31', '00']);
    $time = $pick(['', '', ' 10:00', ' 23:59:59', 'T23:59:59', ' 00:00:00', ' 1:2:3', ' 23:59:59.5', ' 23:59:59.4999995', ' 23:59:59.9999994',
        ' 10:00:00.123', ' 24:00:00', ' 10:60', 'T10', ' 10', '_10:00', ' 10.00.00', ' 10:00:00.', ' 01:00:00+05:00', 'T23:00:00-05:00',
        ' 10:00:00+14:00', ' 10:00:00-14:01', ' 10:00:00+00:00', ' 10:00:00-00:00', ' 10:00:00 +01:00', ' 10:00+01:00', ' 10:00:00.5+01:00',
        ' 10:00:00Z', ' 10:00:00 UTC', ' ', '  ', 'x', ' 10:00:00 ', '.5', '+01:00']);
    $separator = $pick(['-', '-', '-', '/', '.', ':', '', ' ', '--', '_', '-/']);
    $strings[] = $pick(['', '', '', ' ', "\t"]).$year.$separator.$month.$separator.$day.$time;
    $strings[] = $digits(mt_rand(1, 16)).$pick(['', '', '.5', 'T', '.123456789', ' 10:00']);
}

$cases = [];
foreach (array_values(array_unique($strings)) as $text) {
    $pdo->exec('DELETE FROM dates');
    try {
        $pdo->prepare('INSERT INTO dates (d) VALUES (?)')->execute([$text]);
        $stored = $pdo->query('SELECT d FROM dates')->fetchColumn();
    } catch (PDOException) {
        $stored = null;
    }
    $cases[] = ['text' => $text, 'stored' => $stored];
}

echo json_encode($cases, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_INVALID_UTF8_SUBSTITUTE), "\n";

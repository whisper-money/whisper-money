<?php

/*
 * What PHP's `agent:db` prints, and how it exits, for `agent_db_parity.rs`: queries over random
 * values of every type the app's tables hold, as JSON and as a table. They read no table, so the
 * answers depend on MySQL alone. Regenerate from the repository root, against any local database:
 *
 *     APP_ENV=testing php rust/tests/fixtures/agent-db-by-php.php \
 *         > rust/tests/fixtures/agent-db-by-php.json
 */

use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Facades\Artisan;
use Symfony\Component\Console\Output\BufferedOutput;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261223);

$pick = fn (array $from): mixed => $from[mt_rand(0, count($from) - 1)];
$quote = fn (string $text): string => "'".str_replace(['\\', "'"], ['\\\\', "''"], $text)."'";

$texts = ['', 'plain', 'Café España', '日本語', '👍 ok', 'a/b', 'say "hi"', 'back\\slash', "two\nlines", "a\nb\n", "tab\tbed", "it's", '10', '1 < 2', "line\u{2028}break", ' padded '];
$values = [
    fn (): string => 'null',
    fn (): string => (string) mt_rand(-1000000, 1000000),
    fn (): string => $pick(['9223372036854775807', '-9223372036854775808', '18446744073709551615', '9223372036854775808']),
    fn (): string => sprintf('cast(%d as unsigned)', mt_rand(0, 100000)),
    fn (): string => sprintf('cast(%s as decimal(12, %d))', mt_rand(-999999, 999999) / 100, mt_rand(0, 4)),
    fn (): string => sprintf('cast(%s as double)', $pick(['10', '0.1', '-0.5', '1e25', '1.5e-7', '123456789.123', '0', (string) (mt_rand(1, 999999) / 1000), sprintf('%.17e', mt_rand(-999999, 999999) / mt_rand(1, 9999) * 10 ** mt_rand(-12, 18))])),
    fn (): string => sprintf('cast(%s as float)', $pick(['10', '0.1', '1.1', '3.14159', '-2.5', '1000000', '123456.7'])),
    fn (): string => $quote($pick($texts)),
    fn (): string => $quote($pick($texts)),
    fn (): string => sprintf("cast('%04d-%02d-%02d' as date)", mt_rand(1000, 2100), mt_rand(1, 12), mt_rand(1, 28)),
    fn (): string => sprintf("cast('%04d-%02d-%02d %02d:%02d:%02d' as datetime)", mt_rand(1990, 2100), mt_rand(1, 12), mt_rand(1, 28), $pick([0, mt_rand(0, 23)]), $pick([0, 59]), $pick([0, 7])),
    fn (): string => sprintf("cast('%02d:%02d:%02d' as time)", mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59)),
    fn (): string => sprintf('cast(%s as json)', $quote($pick(['{"b": 1, "a": [1, 2.5, null]}', '[]', '"é/"', 'null', 'true']))),
    fn (): string => 'true',
];
$names = ['id', 'name', 'total', 'Año', 'a b', 'x"y', '0', '1', 'multi word name that is wide', 'name'];

$queries = [];
for ($i = 0; $i < 220; $i++) {
    $columns = mt_rand(1, 5);
    $types = array_map(fn (): Closure => $pick($values), range(1, $columns));
    $aliases = array_map(fn (): string => $pick($names), range(1, $columns));
    $rows = [];
    for ($row = mt_rand(1, 4); $row > 0; $row--) {
        $rows[] = 'select '.implode(', ', array_map(
            fn (Closure $type, string $alias): string => $type().' as `'.$alias.'`',
            $types,
            $aliases,
        ));
    }
    $queries[] = implode(' union all ', $rows).($pick([0, 0, 0, 0, 0, 1]) ? ' limit 0' : '');
}

$queries = [
    ...$queries,
    'select 1/3e0 as a, 2e0/3 as b, 1e14 as c, 99999999999999e0 as d, 999999999999999e0 as e, 0.0001e0 as f, 0.00001e0 as g, -0e0 as h, 123456789012345678e0 as i, -1/3e-9 as j',
    'select 0',
    'select 0, 1',
    'select 1, 0',
    'select 1;',
    "select x'ff00' as bin",
    "select x'41' as bin",
    "select b'101' as bits",
    "select 'a%b' like 'a\\%b' as matches",
    '(select 1 as n) union (select 2) order by n desc',
    'with recursive n as (select 1 as v union all select v + 1 from n where v < 4) select * from n',
    "show variables like 'version_comment_that_is_not_there'",
    "show character set like 'utf8mb4'",
    'set @agent = 1',
    'do 1',
    'select ?',
    'select 1; select 2',
    'selec 1',
    'select * from non_existent_table',
    '',
];

$run = function (string $query, ?string $format): array {
    $output = new BufferedOutput;
    $status = Artisan::call('agent:db', ['query' => $query] + ($format === null ? [] : ['--format' => $format]), $output);

    return ['query' => $query, 'format' => $format, 'status' => $status, 'output' => $output->fetch()];
};

$cases = [];
foreach ($queries as $query) {
    foreach ([null, 'table'] as $format) {
        $cases[] = $run($query, $format);
    }
}
foreach (['JSON', 'Table', 'xml', ''] as $format) {
    $cases[] = $run('select 1 as one', $format);
}

echo json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_INVALID_UTF8_SUBSTITUTE | JSON_THROW_ON_ERROR), "\n";

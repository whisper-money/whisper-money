<?php

/**
 * The Rust app's tests build their databases from the schema dump alone, without running the
 * migrations added after it, so a migration missing from the dump is a table or column they
 * never see. Comparing the dump's `migrations` rows with the migration files is enough to tell.
 */

/**
 * The migration names a schema dump marks as run, sorted.
 *
 * @var Closure(string): list<string>
 */
$migrationsInDump = function (string $dump): array {
    preg_match_all("/^INSERT INTO `migrations` .* VALUES \\(\\d+,'([^']+)',\\d+\\);$/m", (string) file_get_contents($dump), $matches);

    return collect($matches[1])->sort()->values()->all();
};

test('the schema dump lists every migration file', function () use ($migrationsInDump): void {
    $root = dirname(__DIR__, 3);
    $dumped = $migrationsInDump($root.'/database/schema/mysql-schema.sql');
    $files = collect(glob($root.'/database/migrations/*.php'))
        ->map(fn (string $path): string => basename($path, '.php'))
        ->all();

    $missing = array_values(array_diff($files, $dumped));
    $withoutFile = array_values(array_diff($dumped, $files));

    // `--schema-path=/dev/null` keeps `migrate` from loading the stale dump first, so the new
    // one is built from the migrations alone. `migrate` creates the database when it is missing.
    expect(['missing from the dump' => $missing, 'in the dump without a file' => $withoutFile])->toBe(
        ['missing from the dump' => [], 'in the dump without a file' => []],
        "database/schema/mysql-schema.sql does not match database/migrations. Refresh it from a database that\n"
        ."does not exist yet (also on a merge conflict in the dump: regenerate it, don't merge it by hand):\n"
        ."  DB_DATABASE=schema_dump_tmp php artisan migrate --force --schema-path=/dev/null\n"
        ."  DB_DATABASE=schema_dump_tmp php artisan schema:dump\n"
        .'then drop the schema_dump_tmp database.',
    );
});

test('it reads the migration names from the dump', function () use ($migrationsInDump): void {
    $dump = (string) tempnam(sys_get_temp_dir(), 'dump');

    try {
        file_put_contents($dump, implode("\n", [
            'CREATE TABLE `migrations` (`id` int);',
            "INSERT INTO `migrations` (`id`, `migration`, `batch`) VALUES (2,'2026_01_02_000000_b',1);",
            "INSERT INTO `migrations` (`id`, `migration`, `batch`) VALUES (1,'2026_01_01_000000_a',1);",
        ]));

        expect($migrationsInDump($dump))->toBe(['2026_01_01_000000_a', '2026_01_02_000000_b']);
    } finally {
        unlink($dump);
    }
});

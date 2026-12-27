<?php

/**
 * The Rust app builds its databases from its own copy of the schema dump
 * (`rust/database/schema/mysql-schema.sql`), without the PHP migrations, so a migration missing
 * from the PHP dump, or a PHP dump the Rust copy doesn't match, is a table or column Rust never
 * sees. Comparing the dump's `migrations` rows with the migration files, and the two dumps, is
 * enough to tell.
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

test('the Rust app\'s schema dump is the PHP app\'s', function (): void {
    $root = dirname(__DIR__, 3);

    // Until the cutover the PHP schema is the reference: a new PHP migration (also one merged
    // from main) reaches Rust by copying the refreshed dump.
    expect(file_get_contents($root.'/rust/database/schema/mysql-schema.sql'))->toBe(
        file_get_contents($root.'/database/schema/mysql-schema.sql'),
        "rust/database/schema/mysql-schema.sql differs from database/schema/mysql-schema.sql. Refresh the PHP\n"
        ."dump first if 'the schema dump lists every migration file' fails too, then copy it to the Rust app\n"
        ."(rust/README.md, \"The database schema\"):\n"
        .'  cp database/schema/mysql-schema.sql rust/database/schema/mysql-schema.sql',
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

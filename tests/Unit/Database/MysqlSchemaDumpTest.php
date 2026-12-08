<?php

/**
 * The Rust app's tests build their databases from the schema dump alone, without running the
 * migrations added after it, so a migration missing from the dump is a table or column they
 * never see. Comparing the dump's `migrations` rows with the migration files is enough to tell.
 */
const SCHEMA_DUMP_REFRESH_COMMAND = 'DB_DATABASE=schema_dump_tmp php artisan migrate --force --schema-path=/dev/null'
    .' && DB_DATABASE=schema_dump_tmp php artisan schema:dump';

/**
 * @return list<string>
 */
function migrationsInSchemaDump(string $dump): array
{
    preg_match_all("/^INSERT INTO `migrations` .* VALUES \\(\\d+,'([^']+)',\\d+\\);$/m", (string) file_get_contents($dump), $matches);

    return collect($matches[1])->sort()->values()->all();
}

/**
 * @return list<string>
 */
function migrationFiles(string $directory): array
{
    return collect(glob($directory.'/*.php'))
        ->map(fn (string $path): string => basename($path, '.php'))
        ->sort()
        ->values()
        ->all();
}

test('the schema dump lists every migration file', function (): void {
    $root = dirname(__DIR__, 3);
    $dumped = migrationsInSchemaDump($root.'/database/schema/mysql-schema.sql');
    $files = migrationFiles($root.'/database/migrations');

    $missing = array_values(array_diff($files, $dumped));
    $removed = array_values(array_diff($dumped, $files));

    expect($missing)->toBe([], sprintf(
        "database/schema/mysql-schema.sql is stale: it lacks %d migration(s) (%s).\n"
        ."Refresh it from a database that does not exist yet (it is created), then drop that database:\n  %s",
        count($missing),
        implode(', ', $missing),
        SCHEMA_DUMP_REFRESH_COMMAND,
    ));
    expect($removed)->toBe([], sprintf(
        "database/schema/mysql-schema.sql lists migration(s) with no file (%s).\n"
        ."Refresh it from a database that does not exist yet (it is created), then drop that database:\n  %s",
        implode(', ', $removed),
        SCHEMA_DUMP_REFRESH_COMMAND,
    ));
});

test('it reads the migration names from the dump', function (): void {
    $dump = tempnam(sys_get_temp_dir(), 'dump');
    file_put_contents($dump, implode("\n", [
        'CREATE TABLE `migrations` (`id` int);',
        "INSERT INTO `migrations` (`id`, `migration`, `batch`) VALUES (2,'2026_01_02_000000_b',1);",
        "INSERT INTO `migrations` (`id`, `migration`, `batch`) VALUES (1,'2026_01_01_000000_a',1);",
    ]));

    expect(migrationsInSchemaDump($dump))->toBe(['2026_01_01_000000_a', '2026_01_02_000000_b']);

    unlink($dump);
});

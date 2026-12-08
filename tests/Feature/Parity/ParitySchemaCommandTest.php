<?php

use App\Services\Parity\Schema\ParityDatabase;
use App\Services\Parity\Schema\PhpSchemaMigrator;
use App\Services\Parity\Schema\RustSchemaMigrator;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\File;
use Illuminate\Support\Facades\Schema;
use Symfony\Component\Console\Command\Command;

const PARITY_SCHEMA_OUTPUT = 'storage/framework/testing/parity-schema/schema-diff.json';

/**
 * Options naming databases of their own on the test database's server, so parallel workers and
 * the developer's `parity_php` / `parity_rust` databases are left alone.
 *
 * @return array<string, string>
 */
function parityDatabaseOptions(): array
{
    $prefix = DB::connection()->getDatabaseName();

    return [
        '--php-database' => "{$prefix}_parity_php",
        '--rust-database' => "{$prefix}_parity_rust",
        '--output' => PARITY_SCHEMA_OUTPUT,
    ];
}

/**
 * Replaces a side's migrations with tables built by hand.
 *
 * @param  class-string<PhpSchemaMigrator|RustSchemaMigrator>  $migrator
 * @param  Closure(string): void  $build  receives the parity connection's name
 */
function fakeSchemaMigrator(string $migrator, Closure $build, bool $cargoInstalled = true): void
{
    $fake = $migrator === PhpSchemaMigrator::class
        ? new readonly class($build) extends PhpSchemaMigrator
        {
            public function __construct(private Closure $build) {}

            public function migrate(ParityDatabase $database): void
            {
                ($this->build)($database->connection);
            }
        }
    : new readonly class($build, $cargoInstalled) extends RustSchemaMigrator
    {
        public function __construct(private Closure $build, private bool $cargoInstalled) {}

        public function cargo(): ?string
        {
            return $this->cargoInstalled ? '/usr/bin/cargo' : null;
        }

        public function migrate(ParityDatabase $database): void
        {
            ($this->build)($database->connection);
        }
    };

    app()->instance($migrator, $fake);
}

function createPostsTable(string $connection, bool $withTitle = true): void
{
    Schema::connection($connection)->create('posts', function (Blueprint $table) use ($withTitle) {
        $table->id();

        if ($withTitle) {
            $table->string('title');
        }
    });
}

afterEach(function () {
    File::deleteDirectory(base_path(dirname(PARITY_SCHEMA_OUTPUT)));
});

it('diffs the schema the PHP migrations build with the one the Rust migrations build', function () {
    $testDatabase = DB::connection()->getDatabaseName();

    // Rust builds one table exactly as PHP does, one with a column missing, and one PHP lacks.
    fakeSchemaMigrator(RustSchemaMigrator::class, function (string $connection) use ($testDatabase) {
        DB::connection($connection)->statement("create table failed_jobs like `{$testDatabase}`.failed_jobs");
        Schema::connection($connection)->create('cache', function (Blueprint $table) {
            $table->string('key')->primary();
            $table->mediumText('value');
        });
        createPostsTable($connection);
    });

    $this->artisan('parity:schema', [...parityDatabaseOptions(), '--check' => true, '--min' => 50])
        ->expectsOutputToContain('identical tables. Wrote '.PARITY_SCHEMA_OUTPUT)
        ->expectsOutputToContain('identical tables is below the 50% floor.')
        ->assertExitCode(Command::FAILURE);

    $diff = json_decode(File::get(base_path(PARITY_SCHEMA_OUTPUT)), true);
    $tables = array_keys($diff['tables']);
    $phpTables = $diff['summary']['tables'] - 1;

    expect($tables)->toBe(collect($tables)->sort()->values()->all())
        ->and($tables)->toContain('users', 'accounts', 'transactions')
        ->not->toContain('migrations')
        ->and($diff['tables']['failed_jobs'])->toBe(['status' => 'identical'])
        ->and($diff['tables']['posts'])->toBe(['status' => 'extra_in_rust'])
        ->and($diff['tables']['users'])->toBe(['status' => 'missing_in_rust'])
        ->and($diff['tables']['cache']['status'])->toBe('different')
        ->and($diff['tables']['cache']['columns'])->toHaveKeys(['expiration'])
        ->and($diff['tables']['cache']['columns']['expiration']['rust'])->toBeNull()
        ->and($diff['summary'])->toMatchArray([
            'identical' => 1,
            'different' => 1,
            'missing_in_rust' => $phpTables - 2,
            'extra_in_rust' => 1,
            'identical_percent' => round(100 / ($phpTables + 1), 2),
        ]);

    expect(DB::select('select schema_name from information_schema.schemata where schema_name like ?', ["{$testDatabase}_parity_%"]))->toBeEmpty();
});

it('passes --check when the identical tables reach the floor', function () {
    fakeSchemaMigrator(PhpSchemaMigrator::class, fn (string $connection) => createPostsTable($connection));
    fakeSchemaMigrator(RustSchemaMigrator::class, fn (string $connection) => createPostsTable($connection));

    $this->artisan('parity:schema', [...parityDatabaseOptions(), '--check' => true, '--min' => 100])
        ->expectsOutputToContain('100% identical tables.')
        ->assertExitCode(Command::SUCCESS);
});

it('exits 0 without --check, however far apart the schemas are', function () {
    fakeSchemaMigrator(PhpSchemaMigrator::class, fn (string $connection) => createPostsTable($connection));
    fakeSchemaMigrator(RustSchemaMigrator::class, fn (string $connection) => createPostsTable($connection, withTitle: false));

    $this->artisan('parity:schema', parityDatabaseOptions())
        ->expectsOutputToContain('0% identical tables.')
        ->assertExitCode(Command::SUCCESS);

    expect(json_decode(File::get(base_path(PARITY_SCHEMA_OUTPUT)), true)['tables']['posts']['columns'])->toHaveKeys(['title']);
});

it('builds only the PHP schema with --php-only, without cargo and without writing a diff', function () {
    fakeSchemaMigrator(PhpSchemaMigrator::class, fn (string $connection) => createPostsTable($connection));
    fakeSchemaMigrator(RustSchemaMigrator::class, fn () => throw new LogicException('Rust must not run'), cargoInstalled: false);

    $this->artisan('parity:schema', [...parityDatabaseOptions(), '--php-only' => true])
        ->expectsOutputToContain('The PHP migrations build 1 tables. No diff written (--php-only).')
        ->assertExitCode(Command::SUCCESS);

    expect(File::exists(base_path(PARITY_SCHEMA_OUTPUT)))->toBeFalse();
});

it('fails with a hint when cargo is missing', function () {
    fakeSchemaMigrator(RustSchemaMigrator::class, fn () => null, cargoInstalled: false);

    $this->artisan('parity:schema', parityDatabaseOptions())
        ->expectsOutputToContain('cargo is not installed')
        ->assertExitCode(Command::FAILURE);
});

it('needs a --min between 0 and 100 with --check', function (array $min) {
    $this->artisan('parity:schema', ['--check' => true, ...$min])
        ->expectsOutputToContain('--check needs --min=<percent>, between 0 and 100.')
        ->assertExitCode(Command::INVALID);
})->with([
    'missing' => [[]],
    'not a number' => [['--min' => 'high']],
    'above 100' => [['--min' => 150]],
    'negative' => [['--min' => -1]],
]);

it('only drops databases named as parity scratch databases', function (string $name) {
    fakeSchemaMigrator(PhpSchemaMigrator::class, fn () => throw new LogicException('must not migrate'));

    $this->artisan('parity:schema', ['--php-only' => true, '--php-database' => $name])
        ->expectsOutputToContain('is not a parity database name')
        ->assertExitCode(Command::FAILURE);
})->with(['mysql', 'sys', 'whisper_money', 'parity', 'parity-php']);

it('refuses to drop the connection\'s own database', function () {
    fakeSchemaMigrator(PhpSchemaMigrator::class, fn () => throw new LogicException('must not migrate'));
    config(['database.connections.parity_named_app' => [...config('database.connections.mysql'), 'database' => 'app_parity_main']]);

    $this->artisan('parity:schema', ['--php-only' => true, '--connection' => 'parity_named_app', '--php-database' => 'app_parity_main'])
        ->expectsOutputToContain("connection's own database")
        ->assertExitCode(Command::FAILURE);
});

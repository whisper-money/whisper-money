<?php

namespace App\Console\Commands;

use App\Services\Parity\Schema\ParityDatabase;
use App\Services\Parity\Schema\PhpSchemaMigrator;
use App\Services\Parity\Schema\RustSchemaMigrator;
use App\Services\Parity\Schema\SchemaDiffer;
use App\Services\Parity\Schema\SchemaReader;
use Illuminate\Console\Command;
use Illuminate\Database\QueryException;
use Illuminate\Support\Facades\File;
use InvalidArgumentException;
use RuntimeException;

class ParitySchemaCommand extends Command
{
    protected $signature = 'parity:schema
        {--connection= : MySQL connection whose server hosts the two databases (defaults to the default connection)}
        {--php-database=parity_php : Database the PHP migrations build (dropped and created again)}
        {--rust-database=parity_rust : Database the Rust migrations build (dropped and created again)}
        {--output=parity/schema-diff.json : Where to write the diff, relative to the project root}
        {--php-only : Only build and read the PHP schema, without Rust (no cargo needed); writes no diff}
        {--check : Fail when the identical tables fall below --min}
        {--min= : With --check, the lowest % of identical tables that passes}';

    protected $description = 'Compare the schema the PHP migrations build with the one the Rust migrations build, table by table';

    public function handle(SchemaReader $reader, SchemaDiffer $differ, PhpSchemaMigrator $php, RustSchemaMigrator $rust): int
    {
        if ($this->option('check') && ! $this->validFloor($this->option('min'))) {
            $this->components->error('--check needs --min=<percent>, between 0 and 100.');

            return static::INVALID;
        }

        if (! $this->option('php-only') && $rust->cargo() === null) {
            $this->components->error(RustSchemaMigrator::MISSING_CARGO);

            return static::FAILURE;
        }

        $connection = $this->option('connection') ?: (string) config('database.default');

        try {
            $phpSchema = $this->build($reader, $connection, (string) $this->option('php-database'), $php->migrate(...));

            if ($this->option('php-only')) {
                $this->components->info(sprintf('The PHP migrations build %d tables. No diff written (--php-only).', count($phpSchema)));

                return static::SUCCESS;
            }

            $rustSchema = $this->build($reader, $connection, (string) $this->option('rust-database'), $rust->migrate(...));
        } catch (InvalidArgumentException|QueryException|RuntimeException $exception) {
            $this->components->error($exception->getMessage());

            return static::FAILURE;
        }

        $diff = $differ->diff($phpSchema, $rustSchema);
        $output = $this->option('output');

        if (! $this->write(str_starts_with($output, '/') ? $output : base_path($output), $diff)) {
            return static::FAILURE;
        }

        $summary = $diff['summary'];
        $this->table(
            ['tables', 'identical', 'different', 'missing in Rust', 'extra in Rust'],
            [[$summary['tables'], $summary['identical'], $summary['different'], $summary['missing_in_rust'], $summary['extra_in_rust']]],
        );
        $this->components->info(sprintf('%s%% identical tables. Wrote %s.', $this->percent($summary['identical_percent']), $output));

        return $this->verdict($summary['identical_percent']);
    }

    private function validFloor(mixed $min): bool
    {
        return is_numeric($min) && $min >= 0 && $min <= 100;
    }

    /**
     * @param  array<string, mixed>  $diff
     */
    private function write(string $path, array $diff): bool
    {
        File::ensureDirectoryExists(dirname($path));

        if (File::put($path, json_encode($diff, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION)."\n") === false) {
            $this->components->error("Could not write {$path}.");

            return false;
        }

        return true;
    }

    /**
     * Migrates a fresh database, reads its schema and drops it.
     *
     * @param  callable(ParityDatabase): void  $migrate
     * @return array<string, mixed>
     */
    private function build(SchemaReader $reader, string $connection, string $name, callable $migrate): array
    {
        $database = ParityDatabase::recreate($connection, $name);

        try {
            $migrate($database);

            return $reader->read($database->connection);
        } finally {
            $database->drop();
        }
    }

    private function verdict(float $percent): int
    {
        if (! $this->option('check') || $percent >= (float) $this->option('min')) {
            return static::SUCCESS;
        }

        $this->components->error(sprintf('%s%% identical tables is below the %s%% floor.', $this->percent($percent), $this->option('min')));

        return static::FAILURE;
    }

    private function percent(float $percent): string
    {
        return rtrim(rtrim(number_format($percent, 2, '.', ''), '0'), '.');
    }
}

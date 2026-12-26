<?php

namespace App\Services\Parity\Schema;

use Illuminate\Support\Facades\Artisan;
use RuntimeException;

/**
 * Builds the PHP app's schema in a parity database, the way a fresh environment gets it: the
 * schema dump first, then the migrations added after it.
 */
readonly class PhpSchemaMigrator
{
    public function __construct(private string $schemaDump = 'database/schema/mysql-schema.sql') {}

    /**
     * @throws RuntimeException when `migrate:fresh` fails
     */
    public function migrate(ParityDatabase $database): void
    {
        // The dump is named after the app's `mysql` connection; the parity connection has
        // another name, so it is passed explicitly.
        $exitCode = Artisan::call('migrate:fresh', [
            '--database' => $database->connection,
            '--schema-path' => base_path($this->schemaDump),
            '--force' => true,
        ]);

        if ($exitCode !== 0) {
            throw new RuntimeException("PHP migrations failed on [{$database->database}]:\n".Artisan::output());
        }
    }
}

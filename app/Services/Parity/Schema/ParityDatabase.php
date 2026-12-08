<?php

namespace App\Services\Parity\Schema;

use Illuminate\Support\Facades\DB;
use InvalidArgumentException;

/**
 * An empty MySQL database, dropped and created again on the server of a base connection, with a
 * connection of its own (`parity_<database>`) registered for it.
 */
final readonly class ParityDatabase
{
    private function __construct(
        public string $connection,
        public string $database,
        private string $baseConnection,
    ) {}

    /**
     * @throws InvalidArgumentException when the base connection is not MySQL, or the name has no
     *                                  `parity_` in it or is the base connection's own database
     */
    public static function recreate(string $baseConnection, string $database): self
    {
        $config = config("database.connections.{$baseConnection}");

        if (! is_array($config) || ($config['driver'] ?? null) !== 'mysql') {
            throw new InvalidArgumentException("The connection [{$baseConnection}] is not a MySQL connection.");
        }

        // The database gets dropped: only names marked as parity scratch databases are accepted,
        // so a typo can't name an app's or MySQL's own schema.
        if (preg_match('/^[A-Za-z0-9_]*parity_[A-Za-z0-9_]+$/', $database) !== 1) {
            throw new InvalidArgumentException("[{$database}] is not a parity database name: it gets dropped, so it must contain `parity_` and only letters, digits and underscores.");
        }

        if ($database === $config['database']) {
            throw new InvalidArgumentException("[{$database}] is the [{$baseConnection}] connection's own database: pick another name, it gets dropped.");
        }

        // A `url` would override the database name set below.
        unset($config['url']);

        $server = "parity_server_{$baseConnection}";
        config(["database.connections.{$server}" => [...$config, 'database' => null]]);

        $charset = $config['charset'] ?? 'utf8mb4';
        $collation = $config['collation'] ?? 'utf8mb4_unicode_ci';

        DB::connection($server)->statement("drop database if exists `{$database}`");
        DB::connection($server)->statement("create database `{$database}` character set {$charset} collate {$collation}");
        DB::purge($server);

        $connection = "parity_{$database}";
        config(["database.connections.{$connection}" => [...$config, 'database' => $database]]);
        DB::purge($connection);

        return new self($connection, $database, $baseConnection);
    }

    /**
     * The connection settings, for a process (the Rust app) that reads the PHP app's `DB_*`
     * variables.
     *
     * @return array{DB_HOST: string, DB_PORT: string, DB_DATABASE: string, DB_USERNAME: string, DB_PASSWORD: string}
     */
    public function environment(): array
    {
        $config = config("database.connections.{$this->connection}");

        return [
            'DB_HOST' => (string) $config['host'],
            'DB_PORT' => (string) $config['port'],
            'DB_DATABASE' => $this->database,
            'DB_USERNAME' => (string) $config['username'],
            'DB_PASSWORD' => (string) $config['password'],
        ];
    }

    /**
     * Drops the database and forgets its connections.
     */
    public function drop(): void
    {
        DB::purge($this->connection);
        DB::connection("parity_server_{$this->baseConnection}")->statement("drop database if exists `{$this->database}`");
        DB::purge("parity_server_{$this->baseConnection}");
    }
}

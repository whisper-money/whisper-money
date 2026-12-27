<?php

namespace App\Services\Parity\Schema;

use Illuminate\Database\ConnectionInterface;
use Illuminate\Support\Facades\DB;

/**
 * Reads a MySQL database's structure from `information_schema` and normalizes it.
 *
 * @phpstan-import-type Schema from SchemaNormalizer
 */
final readonly class SchemaReader
{
    /**
     * Bookkeeping tables of the migration runners, not part of the app's schema: Laravel PHP and
     * Laravel for Rust both record the migrations they ran in a `migrations` table, each with its
     * own columns.
     */
    private const array IGNORED_TABLES = ['migrations'];

    public function __construct(private SchemaNormalizer $normalizer = new SchemaNormalizer) {}

    /**
     * @return Schema
     */
    public function read(string $connection): array
    {
        $database = DB::connection($connection);
        $schema = $database->getDatabaseName();

        // Every column is aliased in lowercase: MySQL 8 names information_schema columns in uppercase.
        return $this->normalizer->normalize(
            $this->rows($database, <<<'SQL'
                select table_name as table_name, engine as engine, table_collation as table_collation
                from information_schema.tables
                where table_schema = ? and table_type = 'BASE TABLE'
                SQL, $schema),
            $this->rows($database, <<<'SQL'
                select table_name as table_name, column_name as column_name, column_type as column_type,
                    is_nullable as is_nullable, column_default as column_default, extra as extra,
                    collation_name as collation_name, generation_expression as generation_expression
                from information_schema.columns
                where table_schema = ?
                SQL, $schema),
            $this->rows($database, <<<'SQL'
                select table_name as table_name, index_name as index_name, non_unique as non_unique,
                    seq_in_index as seq_in_index, column_name as column_name, sub_part as sub_part,
                    expression as expression, index_type as index_type
                from information_schema.statistics
                where table_schema = ?
                SQL, $schema),
            $this->rows($database, <<<'SQL'
                select k.table_name as table_name, k.constraint_name as constraint_name,
                    k.column_name as column_name, k.ordinal_position as ordinal_position,
                    k.referenced_table_name as referenced_table_name,
                    k.referenced_column_name as referenced_column_name,
                    r.update_rule as update_rule, r.delete_rule as delete_rule
                from information_schema.key_column_usage k
                join information_schema.referential_constraints r
                    on r.constraint_schema = k.constraint_schema and r.constraint_name = k.constraint_name
                    and r.table_name = k.table_name
                where k.table_schema = ? and k.referenced_table_name is not null
                SQL, $schema),
            self::IGNORED_TABLES,
        );
    }

    /**
     * @return list<array<string, mixed>>
     */
    private function rows(ConnectionInterface $database, string $query, string $schema): array
    {
        return array_map(
            fn (object $row): array => (array) $row,
            $database->select($query, [$schema]),
        );
    }
}

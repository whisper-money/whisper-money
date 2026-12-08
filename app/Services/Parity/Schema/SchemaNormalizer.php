<?php

namespace App\Services\Parity\Schema;

/**
 * Turns `information_schema` rows into a comparable schema: every table keyed by name, with its
 * options, columns, indexes and foreign keys keyed by name and sorted, so two databases built by
 * different migrations compare equal exactly when their structure is the same.
 *
 * Column order is left out on purpose: it changes nothing a query by column name can see, and
 * matching it would force the Rust migrations to replay every `->after()` of the PHP history.
 *
 * @phpstan-type Column array{type: string, nullable: bool, default: ?string, auto_increment: bool, extra: ?string, collation: ?string, generated: ?string}
 * @phpstan-type Index array{columns: list<string>, unique: bool, type: string}
 * @phpstan-type ForeignKey array{columns: list<string>, references: array{table: string, columns: list<string>}, on_update: string, on_delete: string}
 * @phpstan-type Table array{options: array{engine: ?string, collation: ?string}, columns: array<string, Column>, indexes: array<string, Index>, foreign_keys: array<string, ForeignKey>}
 * @phpstan-type Schema array<string, Table>
 */
final class SchemaNormalizer
{
    /**
     * @param  iterable<array{table_name: string, engine: ?string, table_collation: ?string}>  $tables
     * @param  iterable<array{table_name: string, column_name: string, column_type: string, is_nullable: string, column_default: ?string, extra: ?string, collation_name: ?string, generation_expression: ?string}>  $columns
     * @param  iterable<array{table_name: string, index_name: string, non_unique: int|string, seq_in_index: int|string, column_name: ?string, sub_part: int|string|null, expression: ?string, index_type: string}>  $indexes
     * @param  iterable<array{table_name: string, constraint_name: string, column_name: string, ordinal_position: int|string, referenced_table_name: string, referenced_column_name: string, update_rule: string, delete_rule: string}>  $foreignKeys
     * @param  list<string>  $ignoredTables
     * @return Schema
     */
    public function normalize(iterable $tables, iterable $columns, iterable $indexes, iterable $foreignKeys, array $ignoredTables = []): array
    {
        $columnsByTable = [];

        foreach ($columns as $column) {
            $columnsByTable[$column['table_name']][$column['column_name']] = $this->column($column);
        }

        $indexesByTable = $this->indexes($indexes);
        $foreignKeysByTable = $this->foreignKeys($foreignKeys);
        $schema = [];

        foreach ($tables as $table) {
            $name = $table['table_name'];

            if (in_array($name, $ignoredTables, true)) {
                continue;
            }

            $schema[$name] = [
                'options' => ['engine' => $table['engine'], 'collation' => $table['table_collation']],
                'columns' => $this->sorted($columnsByTable[$name] ?? []),
                'indexes' => $this->sorted($indexesByTable[$name] ?? []),
                'foreign_keys' => $this->sorted($foreignKeysByTable[$name] ?? []),
            ];
        }

        return $this->sorted($schema);
    }

    /**
     * @template T
     *
     * @param  array<string, T>  $entries
     * @return array<string, T>
     */
    private function sorted(array $entries): array
    {
        ksort($entries, SORT_STRING);

        return $entries;
    }

    /**
     * `auto_increment` gets its own flag; the rest of `EXTRA` (`DEFAULT_GENERATED`, `on update
     * CURRENT_TIMESTAMP`, `VIRTUAL GENERATED`…) stays, lowercased, as it tells a literal default
     * from an expression one.
     *
     * @param  array{column_type: string, is_nullable: string, column_default: ?string, extra: ?string, collation_name: ?string, generation_expression: ?string}  $column
     * @return Column
     */
    private function column(array $column): array
    {
        $extra = strtolower(trim((string) $column['extra']));
        $autoIncrement = str_contains($extra, 'auto_increment');
        $extra = trim((string) preg_replace('/\s+/', ' ', str_replace('auto_increment', '', $extra)));

        return [
            'type' => strtolower($column['column_type']),
            'nullable' => strtoupper($column['is_nullable']) === 'YES',
            'default' => $column['column_default'],
            'auto_increment' => $autoIncrement,
            'extra' => $extra === '' ? null : $extra,
            'collation' => $column['collation_name'],
            'generated' => ($column['generation_expression'] ?? '') === '' ? null : $column['generation_expression'],
        ];
    }

    /**
     * @param  iterable<array{table_name: string, index_name: string, non_unique: int|string, seq_in_index: int|string, column_name: ?string, sub_part: int|string|null, expression: ?string, index_type: string}>  $rows
     * @return array<string, array<string, Index>> by table, then index name
     */
    private function indexes(iterable $rows): array
    {
        $indexes = [];
        $parts = [];

        foreach ($rows as $row) {
            $indexes[$row['table_name']][$row['index_name']] ??= [
                'columns' => [],
                'unique' => (int) $row['non_unique'] === 0,
                'type' => strtolower($row['index_type']),
            ];
            $parts[$row['table_name']][$row['index_name']][(int) $row['seq_in_index']] = $this->indexPart($row);
        }

        foreach ($parts as $table => $byIndex) {
            foreach ($byIndex as $name => $columns) {
                ksort($columns);
                $indexes[$table][$name]['columns'] = array_values($columns);
            }
        }

        return $indexes;
    }

    /**
     * A column, `column(length)` for a prefix index, or the expression of a functional index.
     *
     * @param  array{column_name: ?string, sub_part: int|string|null, expression: ?string}  $row
     */
    private function indexPart(array $row): string
    {
        if ($row['column_name'] === null) {
            return "({$row['expression']})";
        }

        return $row['sub_part'] === null ? $row['column_name'] : "{$row['column_name']}({$row['sub_part']})";
    }

    /**
     * @param  iterable<array{table_name: string, constraint_name: string, column_name: string, ordinal_position: int|string, referenced_table_name: string, referenced_column_name: string, update_rule: string, delete_rule: string}>  $rows
     * @return array<string, array<string, ForeignKey>> by table, then constraint name
     */
    private function foreignKeys(iterable $rows): array
    {
        $keys = [];
        $pairs = [];

        foreach ($rows as $row) {
            $keys[$row['table_name']][$row['constraint_name']] ??= [
                'columns' => [],
                'references' => ['table' => $row['referenced_table_name'], 'columns' => []],
                'on_update' => strtolower($row['update_rule']),
                'on_delete' => strtolower($row['delete_rule']),
            ];
            $pairs[$row['table_name']][$row['constraint_name']][(int) $row['ordinal_position']] = [$row['column_name'], $row['referenced_column_name']];
        }

        foreach ($pairs as $table => $byKey) {
            foreach ($byKey as $name => $columns) {
                ksort($columns);
                $keys[$table][$name]['columns'] = array_column($columns, 0);
                $keys[$table][$name]['references']['columns'] = array_column($columns, 1);
            }
        }

        return $keys;
    }
}

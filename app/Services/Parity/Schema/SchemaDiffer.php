<?php

namespace App\Services\Parity\Schema;

/**
 * Compares the schema the PHP migrations build with the one the Rust migrations build, table by
 * table: the content of `parity/schema-diff.json`.
 *
 * @phpstan-import-type Schema from SchemaNormalizer
 *
 * @phpstan-type Change array{php: mixed, rust: mixed}
 * @phpstan-type TableDiff array{status: string, options?: array<string, Change>, columns?: array<string, Change>, indexes?: array<string, Change>, foreign_keys?: array<string, Change>}
 * @phpstan-type Summary array{tables: int, identical: int, different: int, missing_in_rust: int, extra_in_rust: int, identical_percent: float}
 * @phpstan-type Diff array{summary: Summary, tables: array<string, TableDiff>}
 */
final class SchemaDiffer
{
    private const array SECTIONS = ['options', 'columns', 'indexes', 'foreign_keys'];

    /**
     * @param  Schema  $php
     * @param  Schema  $rust
     * @return Diff
     */
    public function diff(array $php, array $rust): array
    {
        $tables = [];

        foreach ($this->names($php, $rust) as $name) {
            $tables[$name] = match (true) {
                ! isset($rust[$name]) => ['status' => TableStatus::MissingInRust->value],
                ! isset($php[$name]) => ['status' => TableStatus::ExtraInRust->value],
                default => $this->table($php[$name], $rust[$name]),
            };
        }

        return ['summary' => $this->summary($tables), 'tables' => $tables];
    }

    /**
     * @param  array<string, array<string, mixed>>  $php
     * @param  array<string, array<string, mixed>>  $rust
     * @return TableDiff
     */
    private function table(array $php, array $rust): array
    {
        $changes = [];

        foreach (self::SECTIONS as $section) {
            $sectionChanges = $this->changes($php[$section], $rust[$section]);

            if ($sectionChanges !== []) {
                $changes[$section] = $sectionChanges;
            }
        }

        $status = $changes === [] ? TableStatus::Identical : TableStatus::Different;

        return ['status' => $status->value, ...$changes];
    }

    /**
     * The entries (columns, indexes, foreign keys or options) that differ, with each side's
     * definition: `null` on the side that lacks the entry.
     *
     * @param  array<string, mixed>  $php
     * @param  array<string, mixed>  $rust
     * @return array<string, Change>
     */
    private function changes(array $php, array $rust): array
    {
        $changes = [];

        foreach ($this->names($php, $rust) as $name) {
            $phpEntry = $php[$name] ?? null;
            $rustEntry = $rust[$name] ?? null;

            if ($phpEntry !== $rustEntry) {
                $changes[$name] = ['php' => $phpEntry, 'rust' => $rustEntry];
            }
        }

        return $changes;
    }

    /**
     * The keys of either side, sorted.
     *
     * @param  array<string, mixed>  $php
     * @param  array<string, mixed>  $rust
     * @return list<string>
     */
    private function names(array $php, array $rust): array
    {
        $names = array_values(array_unique([...array_keys($php), ...array_keys($rust)]));
        sort($names, SORT_STRING);

        return $names;
    }

    /**
     * `identical_percent` is identical tables over every table either side has, so a table only
     * Rust builds counts against it as much as one it misses.
     *
     * @param  array<string, TableDiff>  $tables
     * @return Summary
     */
    private function summary(array $tables): array
    {
        $counts = array_count_values(array_column($tables, 'status'));
        $total = count($tables);
        $identical = $counts[TableStatus::Identical->value] ?? 0;

        return [
            'tables' => $total,
            'identical' => $identical,
            'different' => $counts[TableStatus::Different->value] ?? 0,
            'missing_in_rust' => $counts[TableStatus::MissingInRust->value] ?? 0,
            'extra_in_rust' => $counts[TableStatus::ExtraInRust->value] ?? 0,
            'identical_percent' => $total === 0 ? 100.0 : round($identical / $total * 100, 2),
        ];
    }
}

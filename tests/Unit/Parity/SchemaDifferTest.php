<?php

use App\Services\Parity\Schema\SchemaDiffer;

/**
 * A normalized table with an `id` primary key and the given extra columns.
 *
 * @param  array<string, string>  $columns  name => type
 * @return array<string, mixed>
 */
function normalizedTable(array $columns = [], array $foreignKeys = []): array
{
    $definitions = ['id' => ['type' => 'bigint unsigned', 'nullable' => false, 'default' => null, 'auto_increment' => true, 'extra' => null, 'collation' => null, 'generated' => null]];

    foreach ($columns as $name => $type) {
        $definitions[$name] = ['type' => $type, 'nullable' => false, 'default' => null, 'auto_increment' => false, 'extra' => null, 'collation' => null, 'generated' => null];
    }

    ksort($definitions);

    return [
        'options' => ['engine' => 'InnoDB', 'collation' => 'utf8mb4_unicode_ci'],
        'columns' => $definitions,
        'indexes' => ['PRIMARY' => ['columns' => ['id'], 'unique' => true, 'type' => 'btree']],
        'foreign_keys' => $foreignKeys,
    ];
}

it('reports every table of either side, sorted, with its status', function () {
    $php = [
        'users' => normalizedTable(['email' => 'varchar(255)']),
        'accounts' => normalizedTable(['name' => 'varchar(255)']),
        'budgets' => normalizedTable(),
    ];
    $rust = [
        'users' => normalizedTable(['email' => 'varchar(255)']),
        'accounts' => normalizedTable(['name' => 'text']),
        'rust_only' => normalizedTable(),
    ];

    $diff = (new SchemaDiffer)->diff($php, $rust);

    expect($diff['tables'])->toBe([
        'accounts' => [
            'status' => 'different',
            'columns' => [
                'name' => [
                    'php' => $php['accounts']['columns']['name'],
                    'rust' => $rust['accounts']['columns']['name'],
                ],
            ],
        ],
        'budgets' => ['status' => 'missing_in_rust'],
        'rust_only' => ['status' => 'extra_in_rust'],
        'users' => ['status' => 'identical'],
    ])->and($diff['summary'])->toBe([
        'tables' => 4,
        'identical' => 1,
        'different' => 1,
        'missing_in_rust' => 1,
        'extra_in_rust' => 1,
        'identical_percent' => 25.0,
    ]);
});

it('lists the differing entries of each section with null on the side that lacks them', function () {
    $foreignKey = ['columns' => ['user_id'], 'references' => ['table' => 'users', 'columns' => ['id']], 'on_update' => 'no action', 'on_delete' => 'cascade'];
    $php = normalizedTable(['user_id' => 'char(36)'], ['accounts_user_id_foreign' => $foreignKey]);
    $rust = normalizedTable(['user_id' => 'char(36)', 'extra' => 'int']);
    $rust['options']['collation'] = 'utf8mb4_0900_ai_ci';
    $rust['indexes']['accounts_user_id_index'] = ['columns' => ['user_id'], 'unique' => false, 'type' => 'btree'];

    $table = (new SchemaDiffer)->diff(['accounts' => $php], ['accounts' => $rust])['tables']['accounts'];

    expect($table)->toBe([
        'status' => 'different',
        'options' => ['collation' => ['php' => 'utf8mb4_unicode_ci', 'rust' => 'utf8mb4_0900_ai_ci']],
        'columns' => ['extra' => ['php' => null, 'rust' => $rust['columns']['extra']]],
        'indexes' => ['accounts_user_id_index' => ['php' => null, 'rust' => $rust['indexes']['accounts_user_id_index']]],
        'foreign_keys' => ['accounts_user_id_foreign' => ['php' => $foreignKey, 'rust' => null]],
    ]);
});

it('rounds the percentage and counts two empty schemas as identical', function () {
    $differ = new SchemaDiffer;
    $tables = ['a' => normalizedTable(), 'b' => normalizedTable(), 'c' => normalizedTable()];

    expect($differ->diff($tables, ['a' => normalizedTable()])['summary']['identical_percent'])->toBe(33.33)
        ->and($differ->diff([], [])['summary']['identical_percent'])->toBe(100.0);
});

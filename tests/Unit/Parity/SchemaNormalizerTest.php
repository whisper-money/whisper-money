<?php

use App\Services\Parity\Schema\SchemaNormalizer;

/**
 * One `information_schema.columns` row, with the defaults of a plain NOT NULL column.
 *
 * @param  array<string, mixed>  $overrides
 * @return array<string, mixed>
 */
function informationSchemaColumn(string $table, string $column, string $type, array $overrides = []): array
{
    return [
        'table_name' => $table,
        'column_name' => $column,
        'column_type' => $type,
        'is_nullable' => 'NO',
        'column_default' => null,
        'extra' => '',
        'collation_name' => null,
        'generation_expression' => '',
        ...$overrides,
    ];
}

/**
 * @return array<string, mixed>
 */
function informationSchemaIndexPart(string $table, string $index, int $position, ?string $column, bool $unique = false, array $overrides = []): array
{
    return [
        'table_name' => $table,
        'index_name' => $index,
        'non_unique' => $unique ? 0 : 1,
        'seq_in_index' => $position,
        'column_name' => $column,
        'sub_part' => null,
        'expression' => null,
        'index_type' => 'BTREE',
        ...$overrides,
    ];
}

it('normalizes tables, columns, indexes and foreign keys, sorted by name', function () {
    $schema = (new SchemaNormalizer)->normalize(
        tables: [
            ['table_name' => 'posts', 'engine' => 'InnoDB', 'table_collation' => 'utf8mb4_unicode_ci'],
            ['table_name' => 'migrations', 'engine' => 'InnoDB', 'table_collation' => 'utf8mb4_unicode_ci'],
            ['table_name' => 'authors', 'engine' => 'InnoDB', 'table_collation' => 'utf8mb4_unicode_ci'],
        ],
        columns: [
            informationSchemaColumn('posts', 'title', 'VARCHAR(255)', ['collation_name' => 'utf8mb4_unicode_ci', 'column_default' => 'draft']),
            informationSchemaColumn('posts', 'id', 'bigint unsigned', ['extra' => 'auto_increment']),
            informationSchemaColumn('posts', 'author_id', 'char(36)', ['is_nullable' => 'YES']),
            informationSchemaColumn('posts', 'updated_at', 'timestamp', ['column_default' => 'CURRENT_TIMESTAMP', 'extra' => 'DEFAULT_GENERATED on update CURRENT_TIMESTAMP']),
            informationSchemaColumn('posts', 'slug_length', 'int', ['extra' => 'VIRTUAL GENERATED', 'generation_expression' => 'char_length(`title`)']),
            informationSchemaColumn('authors', 'id', 'char(36)'),
            informationSchemaColumn('migrations', 'id', 'int unsigned', ['extra' => 'auto_increment']),
            informationSchemaColumn('views_are_not_tables', 'id', 'int'),
        ],
        indexes: [
            informationSchemaIndexPart('posts', 'posts_author_id_title_index', 2, 'title', overrides: ['sub_part' => 10]),
            informationSchemaIndexPart('posts', 'PRIMARY', 1, 'id', unique: true),
            informationSchemaIndexPart('posts', 'posts_author_id_title_index', 1, 'author_id'),
            informationSchemaIndexPart('posts', 'posts_lower_title_index', 1, null, overrides: ['expression' => 'lower(`title`)']),
            informationSchemaIndexPart('posts', 'posts_title_fulltext', 1, 'title', overrides: ['index_type' => 'FULLTEXT']),
            informationSchemaIndexPart('authors', 'PRIMARY', 1, 'id', unique: true),
        ],
        foreignKeys: [
            [
                'table_name' => 'posts', 'constraint_name' => 'posts_author_id_foreign', 'column_name' => 'author_id',
                'ordinal_position' => 1, 'referenced_table_name' => 'authors', 'referenced_column_name' => 'id',
                'update_rule' => 'NO ACTION', 'delete_rule' => 'CASCADE',
            ],
        ],
        ignoredTables: ['migrations'],
    );

    expect(array_keys($schema))->toBe(['authors', 'posts'])
        ->and(array_keys($schema['posts']['columns']))->toBe(['author_id', 'id', 'slug_length', 'title', 'updated_at'])
        ->and($schema['posts']['options'])->toBe(['engine' => 'InnoDB', 'collation' => 'utf8mb4_unicode_ci'])
        ->and($schema['posts']['columns']['id'])->toBe([
            'type' => 'bigint unsigned', 'nullable' => false, 'default' => null, 'auto_increment' => true,
            'extra' => null, 'collation' => null, 'generated' => null,
        ])
        ->and($schema['posts']['columns']['title'])->toMatchArray(['type' => 'varchar(255)', 'default' => 'draft', 'collation' => 'utf8mb4_unicode_ci'])
        ->and($schema['posts']['columns']['author_id']['nullable'])->toBeTrue()
        ->and($schema['posts']['columns']['updated_at'])->toMatchArray([
            'default' => 'CURRENT_TIMESTAMP', 'auto_increment' => false, 'extra' => 'default_generated on update current_timestamp',
        ])
        ->and($schema['posts']['columns']['slug_length'])->toMatchArray(['extra' => 'virtual generated', 'generated' => 'char_length(`title`)'])
        ->and($schema['posts']['indexes'])->toBe([
            'PRIMARY' => ['columns' => ['id'], 'unique' => true, 'type' => 'btree'],
            'posts_author_id_title_index' => ['columns' => ['author_id', 'title(10)'], 'unique' => false, 'type' => 'btree'],
            'posts_lower_title_index' => ['columns' => ['(lower(`title`))'], 'unique' => false, 'type' => 'btree'],
            'posts_title_fulltext' => ['columns' => ['title'], 'unique' => false, 'type' => 'fulltext'],
        ])
        ->and($schema['posts']['foreign_keys'])->toBe([
            'posts_author_id_foreign' => [
                'columns' => ['author_id'],
                'references' => ['table' => 'authors', 'columns' => ['id']],
                'on_update' => 'no action',
                'on_delete' => 'cascade',
            ],
        ])
        ->and($schema['authors']['foreign_keys'])->toBe([]);
});

it('keeps the column order of a composite foreign key', function () {
    $row = fn (int $position, string $column, string $referenced): array => [
        'table_name' => 'lines', 'constraint_name' => 'lines_order_foreign', 'column_name' => $column,
        'ordinal_position' => $position, 'referenced_table_name' => 'orders', 'referenced_column_name' => $referenced,
        'update_rule' => 'CASCADE', 'delete_rule' => 'RESTRICT',
    ];

    $schema = (new SchemaNormalizer)->normalize(
        [['table_name' => 'lines', 'engine' => 'InnoDB', 'table_collation' => null]],
        [],
        [],
        [$row(2, 'order_number', 'number'), $row(1, 'order_year', 'year')],
    );

    expect($schema['lines']['foreign_keys']['lines_order_foreign'])->toBe([
        'columns' => ['order_year', 'order_number'],
        'references' => ['table' => 'orders', 'columns' => ['year', 'number']],
        'on_update' => 'cascade',
        'on_delete' => 'restrict',
    ]);
});

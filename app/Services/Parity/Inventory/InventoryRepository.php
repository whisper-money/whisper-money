<?php

namespace App\Services\Parity\Inventory;

use JsonException;
use RuntimeException;

/**
 * Reads and writes `parity/inventory.json`. Writing merges with what is
 * already on disk: the generated fields of every item (`kind`, `source`,
 * `signature`) are replaced, and so are `rust_status` and `rust_ref`, which
 * the Rust markers own. Everything other steps recorded on an item
 * (`covered_by`, and any field they add) is kept for items whose id still exists.
 */
class InventoryRepository
{
    private const array DEFAULTS = [
        'rust_status' => 'missing',
        'rust_ref' => null,
        'covered_by' => [],
    ];

    private const array NOT_IN_RUST = ['rust_status' => 'missing', 'rust_ref' => null];

    /**
     * @return array<string, array<string, mixed>> items keyed by id
     *
     * @throws JsonException
     */
    public function read(string $path): array
    {
        if (! is_file($path)) {
            return [];
        }

        /** @var array{items?: list<array<string, mixed>>} $document */
        $document = json_decode((string) file_get_contents($path), true, flags: JSON_THROW_ON_ERROR);

        return collect($document['items'] ?? [])->keyBy('id')->all();
    }

    /**
     * The document `write()` would put at $path: $items merged with what is there.
     *
     * @param  list<InventoryItem>  $items
     * @param  array<string, array{rust_status: string, rust_ref: string}>  $rust  by id; items not in it are missing in Rust
     */
    public function render(string $path, array $items, array $rust = []): string
    {
        return $this->encode($this->merge($this->read($path), $items, $rust));
    }

    /**
     * @param  list<InventoryItem>  $items
     * @param  array<string, array{rust_status: string, rust_ref: string}>  $rust  by id; items not in it are missing in Rust
     *
     * @throws RuntimeException when the file can't be written
     */
    public function write(string $path, array $items, array $rust = []): void
    {
        $contents = $this->render($path, $items, $rust);

        if (! is_dir(dirname($path)) && ! mkdir(dirname($path), 0755, true)) {
            throw new RuntimeException("Cannot create the directory of {$path}.");
        }

        if (file_put_contents($path, $contents) === false) {
            throw new RuntimeException("Cannot write {$path}.");
        }
    }

    /**
     * Ids on disk that $items no longer have although a later step recorded
     * something on them: regenerating drops that progress, so it must be seen
     * (the item was removed, or its id changed and the progress must move).
     *
     * @param  list<InventoryItem>  $items
     * @return list<string>
     */
    public function orphans(string $path, array $items): array
    {
        $current = array_flip(array_map(fn (InventoryItem $item): string => $item->id, $items));

        return array_keys(array_filter(
            $this->read($path),
            fn (array $item, string $id): bool => ! isset($current[$id]) && $this->hasProgress($item),
            ARRAY_FILTER_USE_BOTH,
        ));
    }

    /**
     * @param  array<string, array<string, mixed>>  $existing
     * @param  list<InventoryItem>  $items
     * @param  array<string, array{rust_status: string, rust_ref: string}>  $rust  by id; items not in it are missing in Rust
     * @return list<array<string, mixed>>
     */
    public function merge(array $existing, array $items, array $rust = []): array
    {
        $merged = array_map(function (InventoryItem $item) use ($existing, $rust): array {
            $generated = ['id' => $item->id, 'kind' => $item->kind, 'source' => $item->source, 'signature' => $item->signature];
            $recorded = array_diff_key($existing[$item->id] ?? [], $generated);

            return $generated + array_merge(self::DEFAULTS, $recorded, $rust[$item->id] ?? self::NOT_IN_RUST);
        }, $items);

        usort($merged, fn (array $a, array $b): int => strcmp($a['id'], $b['id']));

        return $merged;
    }

    /**
     * @param  list<array<string, mixed>>  $items
     */
    public function encode(array $items): string
    {
        return json_encode(
            ['items' => $items],
            JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR,
        )."\n";
    }

    /**
     * Whether a later step recorded anything on $item: one of its fields away
     * from the default, or a field of its own.
     *
     * @param  array<string, mixed>  $item
     */
    private function hasProgress(array $item): bool
    {
        $recorded = array_diff_key($item, array_flip(['id', 'kind', 'source', 'signature']));

        return array_merge(self::DEFAULTS, $recorded) !== self::DEFAULTS;
    }
}

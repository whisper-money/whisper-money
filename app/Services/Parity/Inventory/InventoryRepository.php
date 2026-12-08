<?php

namespace App\Services\Parity\Inventory;

use JsonException;

/**
 * Reads and writes `parity/inventory.json`. Writing merges with what is
 * already on disk: the generated fields of every item are replaced, while the
 * fields other steps own (`rust_status`, `rust_ref`, `covered_by`) are kept for
 * items whose id still exists.
 */
class InventoryRepository
{
    public const array DEFAULTS = [
        'rust_status' => 'missing',
        'rust_ref' => null,
        'covered_by' => [],
    ];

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
     * @param  list<InventoryItem>  $items
     */
    public function write(string $path, array $items): void
    {
        if (! is_dir(dirname($path))) {
            mkdir(dirname($path), 0755, true);
        }

        file_put_contents($path, $this->encode($this->merge($this->read($path), $items)));
    }

    /**
     * @param  array<string, array<string, mixed>>  $existing
     * @param  list<InventoryItem>  $items
     * @return list<array<string, mixed>>
     */
    public function merge(array $existing, array $items): array
    {
        $merged = array_map(fn (InventoryItem $item): array => [
            'id' => $item->id,
            'kind' => $item->kind,
            'source' => $item->source,
            'signature' => $item->signature,
            'rust_status' => $existing[$item->id]['rust_status'] ?? self::DEFAULTS['rust_status'],
            'rust_ref' => $existing[$item->id]['rust_ref'] ?? self::DEFAULTS['rust_ref'],
            'covered_by' => $existing[$item->id]['covered_by'] ?? self::DEFAULTS['covered_by'],
        ], $items);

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
}

<?php

namespace App\Services\Parity\Inventory\Rust;

/**
 * The `rust_status` and `rust_ref` of every inventory item, from the Rust
 * markers: an item with no marker is `missing`. When several markers claim
 * the same item, `done` beats `partial` and the first in file order gives the
 * `rust_ref`.
 */
final readonly class RustStatuses
{
    /**
     * @param  array<string, array{rust_status: string, rust_ref: string}>  $byId
     * @param  list<string>  $unknown  `ref: id` of markers whose id isn't in the inventory
     * @param  array<string, list<string>>  $duplicates  refs of every `done` marker, for ids claimed `done` more than once
     */
    public function __construct(
        public array $byId,
        public array $unknown,
        public array $duplicates,
    ) {}

    /**
     * @param  list<RustMarker>  $markers
     * @param  list<string>  $ids  the inventory's ids
     */
    public static function resolve(array $markers, array $ids): self
    {
        $known = array_flip($ids);
        $byId = [];
        $unknown = [];
        $done = [];

        foreach ($markers as $marker) {
            if (! isset($known[$marker->id])) {
                $unknown[] = "{$marker->ref}: {$marker->id}";

                continue;
            }

            if ($marker->status === RustMarker::DONE) {
                $done[$marker->id][] = $marker->ref;
            }

            $current = $byId[$marker->id] ?? null;

            if ($current === null || ($current['rust_status'] === RustMarker::PARTIAL && $marker->status === RustMarker::DONE)) {
                $byId[$marker->id] = ['rust_status' => $marker->status, 'rust_ref' => $marker->ref];
            }
        }

        ksort($byId, SORT_STRING);

        return new self($byId, $unknown, array_filter($done, fn (array $refs): bool => count($refs) > 1));
    }
}

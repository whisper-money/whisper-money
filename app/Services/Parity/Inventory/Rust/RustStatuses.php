<?php

namespace App\Services\Parity\Inventory\Rust;

use App\Services\Parity\Inventory\InventoryItem;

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
     * @param  array<string, list<string>>  $conflicts  refs of every marker of the ids marked `done` more than once, or both `done` and `partial`
     */
    public function __construct(
        public array $byId,
        public array $unknown,
        public array $conflicts,
    ) {}

    /**
     * @param  list<RustMarker>  $markers
     * @param  list<string>  $ids  the inventory's ids
     */
    public static function resolve(array $markers, array $ids): self
    {
        $known = array_flip($ids);
        $best = [];
        $unknown = [];
        $claimsById = [];

        foreach ($markers as $marker) {
            if (! isset($known[$marker->id])) {
                $unknown[] = "{$marker->ref}: {$marker->id}";

                continue;
            }

            $claimsById[$marker->id][] = $marker;
            $current = $best[$marker->id] ?? null;

            if ($current === null || $marker->status->weight() > $current->status->weight()) {
                $best[$marker->id] = $marker;
            }
        }

        ksort($best, SORT_STRING);

        $conflicts = array_map(
            fn (array $claims): array => array_map(fn (RustMarker $marker): string => "{$marker->ref} ({$marker->status->value})", $claims),
            array_filter($claimsById, self::conflicting(...)),
        );

        return new self(
            array_map(fn (RustMarker $marker): array => ['rust_status' => $marker->status->value, 'rust_ref' => $marker->ref], $best),
            $unknown,
            $conflicts,
        );
    }

    public function of(string $id): RustStatus
    {
        return RustStatus::from($this->byId[$id]['rust_status'] ?? RustStatus::Missing->value);
    }

    /**
     * The share of $items Rust implements, from 0 to 1: a done item counts
     * 1, a partial one 0.5.
     *
     * @param  list<InventoryItem>  $items
     */
    public function share(array $items): float
    {
        if ($items === []) {
            return 0.0;
        }

        return array_sum(array_map(fn (InventoryItem $item): float => $this->of($item->id)->weight(), $items)) / count($items);
    }

    /**
     * Whether the markers of one id disagree or repeat a `done` claim: once
     * the work is done, the other markers are stale.
     *
     * @param  list<RustMarker>  $markers
     */
    private static function conflicting(array $markers): bool
    {
        $done = count(array_filter($markers, fn (RustMarker $marker): bool => $marker->status === RustStatus::Done));

        return $done > 0 && count($markers) > 1;
    }
}

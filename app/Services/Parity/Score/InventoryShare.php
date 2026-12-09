<?php

namespace App\Services\Parity\Score;

/**
 * How much of a set of inventory items Rust implements: done items among all,
 * a partial one counting half. Shared by the scorecard and the README progress.
 */
final class InventoryShare
{
    /**
     * @param  list<array{rust_status: string}>  $items
     * @return array{percent: float|null, items: int, done: int, partial: int, missing: int}
     */
    public static function of(array $items): array
    {
        $statuses = array_count_values(array_column($items, 'rust_status')) + ['done' => 0, 'partial' => 0];
        $done = $statuses['done'];
        $partial = $statuses['partial'];

        return [
            'percent' => count($items) === 0 ? null : round(100 * ($done + $partial / 2) / count($items), 1),
            'items' => count($items),
            'done' => $done,
            'partial' => $partial,
            'missing' => count($items) - $done - $partial,
        ];
    }

    /**
     * The share of each group of items, groups sorted by name.
     *
     * @template TItem of array{kind: string, source: string, rust_status: string}
     *
     * @param  list<TItem>  $items
     * @param  callable(TItem): string  $groupOf
     * @return list<array<string, mixed>> each row `[$label => group, ...self::of(group)]`
     */
    public static function byGroup(array $items, callable $groupOf, string $label): array
    {
        $groups = [];

        foreach ($items as $item) {
            $groups[$groupOf($item)][] = $item;
        }

        ksort($groups, SORT_STRING);

        return array_map(fn (string $name, array $group): array => [$label => $name, ...self::of($group)], array_keys($groups), $groups);
    }
}

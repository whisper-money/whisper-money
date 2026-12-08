<?php

namespace App\Services\Parity\Coverage;

use App\Services\Parity\Inventory\InventoryItem;

/**
 * Joins per-test coverage onto the inventory: an item is covered by every test
 * that executed at least one line of its code (see RegionResolver).
 */
final readonly class CoverageMapper
{
    public function __construct(private RegionResolver $regions) {}

    /**
     * @param  list<InventoryItem>  $items
     */
    public function map(array $items, CoverageReport $report, TestNames $names): CoverageMap
    {
        $coveredBy = [];
        $unresolvable = [];

        foreach ($items as $item) {
            try {
                $coveredBy[$item->id] = $this->testsCovering($item, $report, $names);
            } catch (UnresolvableItem $exception) {
                $unresolvable[$item->id] = $exception->getMessage();
            }
        }

        $tests = $report->testNames();

        return new CoverageMap(
            $items,
            $coveredBy,
            unmatchedTests: array_values(array_filter($tests, fn (string $name): bool => $names->idsOf($name) === [])),
            ambiguousTests: array_values(array_filter($tests, $names->isAmbiguous(...))),
            unresolvableItems: $unresolvable,
        );
    }

    /**
     * @return list<string>|null null when coverage can't tell: the item maps to no code
     *                           (see RegionResolver), or to none the run could execute
     */
    private function testsCovering(InventoryItem $item, CoverageReport $report, TestNames $names): ?array
    {
        $regions = array_filter(
            $this->regions->resolve($item) ?? [],
            fn (CodeRegion $region): bool => $region->lines !== [] && $report->measures($region),
        );

        if ($regions === []) {
            return null;
        }

        $ids = [];

        foreach ($regions as $region) {
            foreach ($report->testsExecuting($region) as $name) {
                array_push($ids, ...$names->idsOf($name));
            }
        }

        $ids = array_values(array_unique($ids));
        sort($ids, SORT_STRING);

        return $ids;
    }
}

<?php

namespace App\Services\Parity\Coverage;

use App\Services\Parity\Inventory\InventoryItem;

/**
 * The tests covering each inventory item, as `parity:coverage` records them in `parity/coverage.json`:
 * a sorted list of test IDs, empty for a gap, null when coverage can't tell.
 */
final readonly class CoverageMap
{
    private const string TOTAL = 'total';

    /**
     * @param  list<InventoryItem>  $items
     * @param  array<string, list<string>|null>  $coveredBy  by item id
     * @param  list<string>  $unmatchedTests  coverage test names with no ID in `parity/tests.json`
     * @param  list<string>  $ambiguousTests  coverage test names standing for several IDs, all counted
     * @param  array<string, string>  $unresolvableItems  item id → why its code can't be found
     */
    public function __construct(
        private array $items,
        private array $coveredBy,
        public array $unmatchedTests = [],
        public array $ambiguousTests = [],
        public array $unresolvableItems = [],
    ) {}

    /**
     * The tests covering every item, by item id sorted: the content of `parity/coverage.json`.
     *
     * @return array<string, list<string>|null>
     */
    public function coveredBy(): array
    {
        $coveredBy = $this->coveredBy;
        ksort($coveredBy, SORT_STRING);

        return $coveredBy;
    }

    /**
     * Items no test covers, by kind: the content of `parity/gaps.json`.
     *
     * @return array<string, list<string>>
     */
    public function gaps(): array
    {
        $gaps = [];

        foreach ($this->items as $item) {
            if ($this->coveredBy[$item->id] === []) {
                $gaps[$item->kind][] = $item->id;
            }
        }

        ksort($gaps, SORT_STRING);

        return array_map(function (array $ids): array {
            sort($ids, SORT_STRING);

            return $ids;
        }, $gaps);
    }

    /**
     * Per kind, then for every item (kind `total`): items, covered, gaps, not
     * applicable, and the % covered of the applicable ones.
     *
     * @return list<array{kind: string, items: int, covered: int, gaps: int, not_applicable: int, percent: float|null}>
     */
    public function summary(): array
    {
        $rows = [];

        foreach ($this->items as $item) {
            $status = match ($this->coveredBy[$item->id]) {
                null => 'not_applicable',
                [] => 'gaps',
                default => 'covered',
            };

            foreach ([$item->kind, self::TOTAL] as $kind) {
                $rows[$kind] ??= ['kind' => $kind, 'items' => 0, 'covered' => 0, 'gaps' => 0, 'not_applicable' => 0];
                $rows[$kind]['items']++;
                $rows[$kind][$status]++;
            }
        }

        $total = $rows[self::TOTAL] ?? null;
        unset($rows[self::TOTAL]);
        ksort($rows, SORT_STRING);

        return array_map(function (array $row): array {
            $applicable = $row['covered'] + $row['gaps'];

            return $row + ['percent' => $applicable === 0 ? null : round(100 * $row['covered'] / $applicable, 1)];
        }, array_values(array_filter([...$rows, $total])));
    }
}

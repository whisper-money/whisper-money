<?php

namespace App\Services\Parity\Progress;

use App\Services\Parity\Score\Baseline;
use App\Services\Parity\Score\InvalidScoreInputException;
use App\Services\Parity\Score\InventoryDomain;
use App\Services\Parity\Score\InventoryShare;
use App\Services\Parity\Score\OutOfScope;
use App\Services\Parity\Score\Proof;
use App\Services\Parity\Score\ScoreInputs;

/**
 * How far the Laravel → Laravel Rust migration is, worked out from committed files only
 * (never from a CI run), so the README can show it and CI can check it is current:
 *
 * - behaviour: the tests of `parity/baseline.json` (they passed against Rust and must keep
 *   passing) among every test of `parity/tests.json`. The scorecard divides by the tests
 *   passing on PHP in a run instead, which no committed file records;
 * - inventory: the items of `parity/inventory.json` Rust implements, a partial one counting half;
 * - schema: the floor of `parity/baseline.json`, the % of identical tables Rust can't drop below;
 * - out of scope: what `parity/out-of-scope.json` leaves out of the first two;
 * - overall: their weighted average, {@see self::WEIGHTS}.
 */
final readonly class MigrationProgress
{
    /**
     * How much each measure weighs in the overall %: behaviour is what users see, the
     * inventory what is left to write, the schema mostly a by-product of porting.
     *
     * @var array{behaviour: float, inventory: float, schema: float}
     */
    public const array WEIGHTS = ['behaviour' => 0.5, 'inventory' => 0.4, 'schema' => 0.1];

    /**
     * @param  array{percent: float|null, passing: int, tests: int, by_proof: array{portable: int, ported: int, covered_by: int}}  $behaviour
     * @param  array{percent: float|null, items: int, done: int, partial: int, missing: int}  $inventory
     * @param  array{tests: int, items: int}  $outOfScope
     * @param  list<array<string, mixed>>  $byKind  {@see InventoryShare::byGroup()} rows, by kind
     * @param  list<array<string, mixed>>  $byDomain  {@see InventoryShare::byGroup()} rows, by domain
     */
    public function __construct(
        public array $behaviour,
        public array $inventory,
        public float $schema,
        public array $outOfScope,
        public array $byKind,
        private array $byDomain,
    ) {}

    /**
     * @param  array{tests: string, inventory: string, baseline: string, scope: string}  $paths
     *
     * @throws InvalidScoreInputException when a file is missing or malformed
     */
    public static function fromFiles(array $paths): self
    {
        /** @var list<array{id: string, file: string, class: string, rust_port: string|null, covered_by?: string}> $catalog */
        $catalog = array_values(ScoreInputs::json($paths['tests']));
        /** @var list<array{id: string, kind: string, source: string, rust_status: string}> $inventory */
        $inventory = array_values(ScoreInputs::json($paths['inventory'], 'items'));
        $baseline = Baseline::fromFile($paths['baseline']);

        $scope = OutOfScope::fromFile($paths['scope']);
        $tests = $scope->testsInScope($catalog);
        $items = $scope->itemsInScope($inventory);

        $locked = array_flip($baseline->tests);
        $byProof = Proof::count(array_values(array_filter($tests, fn (array $test): bool => isset($locked[$test['id']]))));
        $passing = array_sum($byProof);

        return new self(
            behaviour: [
                'percent' => $tests === [] ? null : round(100 * $passing / count($tests), 1),
                'passing' => $passing,
                'tests' => count($tests),
                'by_proof' => $byProof,
            ],
            inventory: InventoryShare::of($items),
            schema: round($baseline->schemaFloor, 1),
            outOfScope: ['tests' => count($catalog) - count($tests), 'items' => count($inventory) - count($items)],
            byKind: InventoryShare::byGroup($items, fn (array $item): string => $item['kind'], 'kind'),
            byDomain: InventoryShare::byGroup($items, fn (array $item): string => InventoryDomain::of($item['source']), 'domain'),
        );
    }

    /**
     * The weighted average of the three measures; one without a denominator counts as 0.
     */
    public function overall(): float
    {
        return round(
            self::WEIGHTS['behaviour'] * ($this->behaviour['percent'] ?? 0.0)
            + self::WEIGHTS['inventory'] * ($this->inventory['percent'] ?? 0.0)
            + self::WEIGHTS['schema'] * $this->schema,
            1,
        );
    }

    /**
     * The domains with the most inventory items left to port (missing, then partial), most first.
     *
     * @return list<array<string, mixed>>
     */
    public function domainsLeft(int $limit): array
    {
        $left = array_values(array_filter($this->byDomain, fn (array $row): bool => $row['missing'] + $row['partial'] > 0));

        usort($left, fn (array $a, array $b): int => [$b['missing'], $b['partial'], $a['domain']] <=> [$a['missing'], $a['partial'], $b['domain']]);

        return array_slice($left, 0, $limit);
    }
}

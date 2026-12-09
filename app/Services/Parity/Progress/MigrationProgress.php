<?php

namespace App\Services\Parity\Progress;

use App\Services\Parity\Score\Baseline;
use App\Services\Parity\Score\InvalidScoreInputException;
use App\Services\Parity\Score\InventoryDomain;
use App\Services\Parity\Score\InventoryShare;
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
     * @param  array{percent: float|null, passing: int, tests: int}  $behaviour
     * @param  array{percent: float|null, items: int, done: int, partial: int, missing: int}  $inventory
     * @param  list<array<string, mixed>>  $byKind  {@see InventoryShare::byGroup()} rows, by kind
     * @param  list<array<string, mixed>>  $byDomain  {@see InventoryShare::byGroup()} rows, by domain
     */
    public function __construct(
        public array $behaviour,
        public array $inventory,
        public float $schema,
        public array $byKind,
        private array $byDomain,
    ) {}

    /**
     * @param  array{tests: string, inventory: string, baseline: string}  $paths
     *
     * @throws InvalidScoreInputException when a file is missing or malformed
     */
    public static function fromFiles(array $paths): self
    {
        /** @var list<array{id: string}> $tests */
        $tests = array_values(ScoreInputs::json($paths['tests']));
        /** @var list<array{kind: string, source: string, rust_status: string}> $items */
        $items = array_values(ScoreInputs::json($paths['inventory'], 'items'));
        $baseline = Baseline::fromFile($paths['baseline']);

        $passing = count(array_intersect($baseline->tests, array_column($tests, 'id')));

        return new self(
            behaviour: [
                'percent' => $tests === [] ? null : round(100 * $passing / count($tests), 1),
                'passing' => $passing,
                'tests' => count($tests),
            ],
            inventory: InventoryShare::of($items),
            schema: round($baseline->schemaFloor, 1),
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

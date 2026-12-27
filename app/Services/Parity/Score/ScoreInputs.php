<?php

namespace App\Services\Parity\Score;

/**
 * Everything `parity:score` reads, already parsed.
 */
final readonly class ScoreInputs
{
    /**
     * @param  list<array{id: string, file: string, suite: string, class: string, rust_port: string|null, covered_by?: string}>  $tests  `parity/tests.json`, without the tests out of scope
     * @param  list<array{id: string, kind: string, source: string, rust_status: string}>  $inventory  the items of `parity/inventory.json`, without the ones out of scope
     * @param  array<string, list<string>|null>  $coverage  `parity/coverage.json`, without the items out of scope
     * @param  array<string, list<string>>  $gaps  by kind, from `parity/gaps.json`, without the items out of scope
     * @param  array{tables: int, identical: int, identical_percent: float}  $schema  the summary of `parity/schema-diff.json`
     * @param  TestResults  $php  the Pest run against PHP (the oracle)
     * @param  TestResults  $rust  the Pest run(s) against Rust (`PARITY_TARGET=rust`)
     * @param  TestResults  $cargo  the `cargo test` run, by Rust test name
     * @param  ExercisedTests  $exercised  the rust-mode tests that reached a route Rust implements
     * @param  list<string>  $excludedTests  the IDs of the tests out of scope
     * @param  int  $excludedItems  how many inventory items are out of scope
     */
    public function __construct(
        public array $tests,
        public array $inventory,
        public array $coverage,
        public array $gaps,
        public array $schema,
        public TestResults $php,
        public TestResults $rust,
        public TestResults $cargo,
        public Baseline $baseline,
        public Waivers $waivers,
        public ExercisedTests $exercised,
        public OutOfScope $outOfScope,
        public array $excludedTests,
        public int $excludedItems,
    ) {}

    /**
     * These inputs with another baseline and waivers, as `--update-baseline` rewrites them.
     */
    public function withBaseline(Baseline $baseline, Waivers $waivers): self
    {
        return new self(
            $this->tests, $this->inventory, $this->coverage, $this->gaps, $this->schema,
            $this->php, $this->rust, $this->cargo, $baseline, $waivers, $this->exercised,
            $this->outOfScope, $this->excludedTests, $this->excludedItems,
        );
    }

    /**
     * @param  array{tests: string, inventory: string, coverage: string, gaps: string, schema: string, baseline: string, waivers: string, scope: string}  $paths
     * @param  array{php: list<string>, rust: list<string>, cargo: list<string>, exercised: list<string>}  $runs
     *
     * @throws InvalidScoreInputException when a file is missing or malformed
     */
    public static function fromFiles(array $paths, array $runs): self
    {
        $schema = self::json($paths['schema'], 'summary');
        $scope = OutOfScope::fromFile($paths['scope']);
        /** @var list<array{id: string, file: string, suite: string, class: string, rust_port: string|null, covered_by?: string}> $catalog */
        $catalog = array_values(self::json($paths['tests']));
        $tests = $scope->testsInScope($catalog);
        /** @var list<array{id: string, kind: string, source: string, rust_status: string}> $items */
        $items = array_values(self::json($paths['inventory'], 'items'));
        $inventory = $scope->itemsInScope($items);

        return new self(
            tests: $tests,
            inventory: $inventory,
            coverage: array_diff_key(self::json($paths['coverage']), $scope->inventory),
            gaps: array_filter(array_map(
                fn (array $ids): array => array_values(array_diff($ids, array_keys($scope->inventory))),
                self::json($paths['gaps'], 'gaps'),
            )),
            schema: [
                'tables' => (int) ($schema['tables'] ?? 0),
                'identical' => (int) ($schema['identical'] ?? 0),
                'identical_percent' => (float) ($schema['identical_percent'] ?? 0),
            ],
            php: TestResults::fromJunit($runs['php']),
            rust: TestResults::fromJunit($runs['rust']),
            cargo: TestResults::fromCargo($runs['cargo']),
            baseline: Baseline::fromFile($paths['baseline']),
            waivers: Waivers::fromFile($paths['waivers']),
            exercised: ExercisedTests::fromJsonl($runs['exercised']),
            outOfScope: $scope,
            excludedTests: array_values(array_diff(array_column($catalog, 'id'), array_column($tests, 'id'))),
            excludedItems: count($items) - count($inventory),
        );
    }

    /**
     * A JSON file of the parity tooling, or the value under `$key` in it.
     *
     * @return array<array-key, mixed>
     *
     * @throws InvalidScoreInputException when the file is missing or the value is not an array
     */
    public static function json(string $path, ?string $key = null): array
    {
        $document = is_file($path) ? json_decode((string) file_get_contents($path), true) : null;
        $value = $key === null ? $document : ($document[$key] ?? null);

        if (! is_array($value)) {
            throw new InvalidScoreInputException(is_file($path)
                ? "{$path} is not what the parity tooling writes".($key === null ? '.' : ": it has no `{$key}`.")
                : "{$path} does not exist.");
        }

        return $value;
    }
}

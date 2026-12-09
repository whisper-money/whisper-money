<?php

namespace App\Services\Parity\Score;

/**
 * Everything `parity:score` reads, already parsed.
 */
final readonly class ScoreInputs
{
    /**
     * @param  list<array{id: string, file: string, suite: string, class: string, rust_port: string|null}>  $tests  `parity/tests.json`
     * @param  list<array{id: string, kind: string, source: string, rust_status: string}>  $inventory  the items of `parity/inventory.json`
     * @param  array<string, list<string>|null>  $coverage  `parity/coverage.json`
     * @param  array<string, list<string>>  $gaps  by kind, from `parity/gaps.json`
     * @param  array{tables: int, identical: int, identical_percent: float}  $schema  the summary of `parity/schema-diff.json`
     * @param  TestResults  $php  the Pest run against PHP (the oracle)
     * @param  TestResults  $rust  the Pest run(s) against Rust (`PARITY_TARGET=rust`)
     * @param  TestResults  $cargo  the `cargo test` run, by Rust test name
     * @param  ExercisedTests  $exercised  the rust-mode tests that reached a route Rust implements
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
    ) {}

    /**
     * These inputs with another baseline and waivers, as `--update-baseline` rewrites them.
     */
    public function withBaseline(Baseline $baseline, Waivers $waivers): self
    {
        return new self(
            $this->tests, $this->inventory, $this->coverage, $this->gaps, $this->schema,
            $this->php, $this->rust, $this->cargo, $baseline, $waivers, $this->exercised,
        );
    }

    /**
     * @param  array{tests: string, inventory: string, coverage: string, gaps: string, schema: string, baseline: string, waivers: string}  $paths
     * @param  array{php: list<string>, rust: list<string>, cargo: list<string>, exercised: list<string>}  $runs
     *
     * @throws InvalidScoreInputException when a file is missing or malformed
     */
    public static function fromFiles(array $paths, array $runs): self
    {
        $schema = self::json($paths['schema'], 'summary');

        return new self(
            tests: self::json($paths['tests']),
            inventory: self::json($paths['inventory'], 'items'),
            coverage: self::json($paths['coverage']),
            gaps: self::json($paths['gaps'], 'gaps'),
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

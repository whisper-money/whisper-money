<?php

namespace App\Services\Parity\Score;

use App\Services\Parity\Tests\TestIdentifier;
use SimpleXMLElement;

/**
 * The outcome of every test of one or more runs, by test ID: Pest runs read
 * from their JUnit reports (IDs as in `parity/tests.json`), `cargo test` runs
 * from their output (IDs are the Rust test names, which `rust_port` refers to).
 */
final readonly class TestResults
{
    /**
     * `cargo test`'s human output: `test accounts::tests::it_lists ... ok`, with ` - should panic`
     * after the name of a `#[should_panic]` test.
     */
    private const string CARGO_LINE = '/^test (\S+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)\b/';

    /**
     * The line `cargo test` prints before each test binary's results.
     */
    private const string CARGO_BINARY = '/^\s+(?:Running|Doc-tests) (.+)$/';

    /**
     * The binaries that hold the files of `rust/tests/` as modules.
     */
    private const string TEST_SUITES = 'tests/suites/';

    private const array CARGO_EVENTS = [
        'ok' => TestOutcome::Passed,
        'FAILED' => TestOutcome::Failed,
        'failed' => TestOutcome::Failed,
        'ignored' => TestOutcome::Skipped,
    ];

    /**
     * @param  array<string, TestOutcome>  $outcomes
     */
    public function __construct(private array $outcomes = []) {}

    /**
     * Reads Pest JUnit reports (`--log-junit`); a test in several of them (shards,
     * dataset rows) fails when it failed in any.
     *
     * @param  list<string>  $paths
     *
     * @throws InvalidScoreInputException when a report can't be read
     */
    public static function fromJunit(array $paths): self
    {
        $outcomes = [];

        foreach ($paths as $path) {
            foreach (self::testcases($path) as $testcase) {
                self::record($outcomes, TestIdentifier::fromJunitTestcase($testcase), self::junitOutcome($testcase));
            }
        }

        return new self($outcomes);
    }

    /**
     * Reads `cargo test` output: libtest's JSON lines (`--format json`), or its
     * human output (`test name ... ok`). Other lines are ignored. A test of `rust/tests/`
     * is named inside its file, without the file's module: what a suite
     * (`tests/suites/`) prints as `accounts::it_lists` is `it_lists`.
     *
     * @param  list<string>  $paths
     *
     * @throws InvalidScoreInputException when a file can't be read
     */
    public static function fromCargo(array $paths): self
    {
        $outcomes = [];

        foreach ($paths as $path) {
            $inFileModules = false;

            foreach (self::lines($path) as $line) {
                if (preg_match(self::CARGO_BINARY, $line, $binary) === 1) {
                    $inFileModules = str_starts_with($binary[1], self::TEST_SUITES);
                }

                $result = self::cargoResult($line);

                if ($result !== null) {
                    $name = $inFileModules ? preg_replace('/^\w+::/', '', $result[0]) : $result[0];
                    self::record($outcomes, $name, $result[1]);
                }
            }
        }

        return new self($outcomes);
    }

    public function outcome(string $id): ?TestOutcome
    {
        return $this->outcomes[$id] ?? null;
    }

    public function passed(string $id): bool
    {
        return ($this->outcomes[$id] ?? null) === TestOutcome::Passed;
    }

    /**
     * @return list<string>
     */
    public function ids(): array
    {
        return array_keys($this->outcomes);
    }

    /**
     * @param  array<string, TestOutcome>  $outcomes
     */
    private static function record(array &$outcomes, string $id, TestOutcome $outcome): void
    {
        $outcomes[$id] = isset($outcomes[$id]) ? $outcomes[$id]->combine($outcome) : $outcome;
    }

    /**
     * @return list<SimpleXMLElement>
     */
    private static function testcases(string $path): array
    {
        $xml = is_file($path) ? @simplexml_load_file($path) : false;

        if ($xml === false) {
            throw new InvalidScoreInputException("{$path} is not a readable JUnit report.");
        }

        return $xml->xpath('//testcase') ?: [];
    }

    private static function junitOutcome(SimpleXMLElement $testcase): TestOutcome
    {
        return match (true) {
            isset($testcase->failure) || isset($testcase->error) => TestOutcome::Failed,
            isset($testcase->skipped) => TestOutcome::Skipped,
            default => TestOutcome::Passed,
        };
    }

    /**
     * @return list<string>
     */
    private static function lines(string $path): array
    {
        $contents = is_file($path) ? file_get_contents($path) : false;

        if ($contents === false) {
            throw new InvalidScoreInputException("Cannot read the cargo test results in {$path}.");
        }

        return preg_split('/\R/', $contents) ?: [];
    }

    /**
     * @return array{0: string, 1: TestOutcome}|null
     */
    private static function cargoResult(string $line): ?array
    {
        $event = str_starts_with($line, '{') ? json_decode($line, true) : null;

        if (is_array($event)) {
            $outcome = ($event['type'] ?? null) === 'test' ? (self::CARGO_EVENTS[$event['event'] ?? ''] ?? null) : null;

            return $outcome === null || ! is_string($event['name'] ?? null) ? null : [$event['name'], $outcome];
        }

        return preg_match(self::CARGO_LINE, $line, $matches) === 1 ? [$matches[1], self::CARGO_EVENTS[$matches[2]]] : null;
    }
}

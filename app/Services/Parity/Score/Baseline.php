<?php

namespace App\Services\Parity\Score;

use App\Services\Parity\JsonFile;

/**
 * `parity/baseline.json`: the tests that passed against Rust once and must keep
 * passing, and the schema % the Rust migrations must not drop below. It only
 * grows: `--update-baseline` adds tests and raises the floor, and a test
 * leaves it only through a waiver.
 */
final readonly class Baseline
{
    /**
     * @param  list<string>  $tests  sorted test IDs
     */
    public function __construct(public array $tests = [], public float $schemaFloor = 0.0) {}

    /**
     * An empty baseline when there is no file yet.
     *
     * @throws InvalidScoreInputException when the file is not a baseline
     */
    public static function fromFile(string $path): self
    {
        if (! is_file($path)) {
            return new self;
        }

        $document = json_decode((string) file_get_contents($path), true);
        $tests = is_array($document) ? ($document['tests'] ?? null) : null;
        $valid = is_array($tests) && array_is_list($tests) && array_filter($tests, is_string(...)) === $tests;

        if (! $valid || ! is_numeric($document['schema_floor'] ?? null)) {
            throw new InvalidScoreInputException("{$path} is not a baseline: it needs `schema_floor` (a number) and `tests` (a list of test IDs).");
        }

        /** @var list<string> $tests */
        return new self($tests, (float) $document['schema_floor']);
    }

    /**
     * This baseline plus the tests passing now, with the floor raised to the schema % now.
     *
     * @param  list<string>  $passing
     */
    public function raisedTo(array $passing, float $schemaPercent): self
    {
        $tests = array_values(array_unique([...$this->tests, ...$passing]));
        sort($tests, SORT_STRING);

        return new self($tests, max($this->schemaFloor, $schemaPercent));
    }

    /**
     * This baseline without these tests. Only for fixing the measurement (`--prune-vacuous`): a test
     * that stops passing leaves the baseline through a waiver, not this.
     *
     * @param  list<string>  $ids
     */
    public function without(array $ids): self
    {
        return new self(array_values(array_diff($this->tests, $ids)), $this->schemaFloor);
    }

    public function encode(): string
    {
        return JsonFile::encode(['schema_floor' => $this->schemaFloor, 'tests' => $this->tests]);
    }
}

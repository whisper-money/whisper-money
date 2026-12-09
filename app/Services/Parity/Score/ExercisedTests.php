<?php

namespace App\Services\Parity\Score;

/**
 * The rust-mode sidecar (`build/parity/rust-exercised-*.jsonl`): which tests reached a route Rust
 * implements, as the Pest driver records it, one JSON line per test (or dataset row),
 * `{"id": "<test ID>", "routes": ["GET /privacy"]}`. A test passing against Rust without
 * reaching one is vacuous: it proves nothing about the Rust code (a `404` from the fallback for a
 * route Rust lacks passes a test expecting `404` just the same).
 */
final readonly class ExercisedTests
{
    /**
     * @param  array<string, true>  $exercised  test IDs, as keys
     */
    public function __construct(private array $exercised = []) {}

    /**
     * A test with several lines (dataset rows, shards) counts as exercised when any of them is.
     *
     * @param  list<string>  $paths
     *
     * @throws InvalidScoreInputException when a file can't be read or a line isn't a record
     */
    public static function fromJsonl(array $paths): self
    {
        $exercised = [];

        foreach ($paths as $path) {
            $contents = is_file($path) ? file_get_contents($path) : false;

            if ($contents === false) {
                throw new InvalidScoreInputException("Cannot read the rust-mode sidecar {$path}.");
            }

            foreach (preg_split('/\R/', $contents, flags: PREG_SPLIT_NO_EMPTY) ?: [] as $number => $line) {
                $record = json_decode($line, true);

                if (! is_array($record) || ! is_string($record['id'] ?? null) || ! is_array($record['routes'] ?? null)) {
                    throw new InvalidScoreInputException("{$path}, line ".($number + 1).': not a {"id", "routes"} record of the rust-mode driver.');
                }

                if ($record['routes'] !== []) {
                    $exercised[$record['id']] = true;
                }
            }
        }

        return new self($exercised);
    }

    public function covers(string $id): bool
    {
        return isset($this->exercised[$id]);
    }
}

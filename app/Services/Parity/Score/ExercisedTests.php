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
     * @param  array<string, bool>  $exercised  by test ID
     */
    public function __construct(private array $exercised = []) {}

    /**
     * A test with several lines (one per dataset row) counts as exercised only when every one is,
     * as it passes only when every row does: a row that met only the fallback is vacuous.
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

            foreach (preg_split('/\R/', $contents) ?: [] as $number => $line) {
                if (trim($line) === '') {
                    continue;
                }

                [$id, $routes] = self::record($line, "{$path}, line ".($number + 1));
                $exercised[$id] = ($exercised[$id] ?? true) && $routes !== [];
            }
        }

        return new self(array_filter($exercised));
    }

    public function covers(string $id): bool
    {
        return isset($this->exercised[$id]);
    }

    /**
     * @return array{0: string, 1: array<array-key, mixed>} the test ID and the routes it reached
     *
     * @throws InvalidScoreInputException
     */
    private static function record(string $line, string $where): array
    {
        $record = json_decode($line, true);

        if (! is_array($record) || ! is_string($record['id'] ?? null) || ! is_array($record['routes'] ?? null)) {
            throw new InvalidScoreInputException("{$where}: not a {\"id\", \"routes\"} record of the rust-mode driver.");
        }

        return [$record['id'], $record['routes']];
    }
}

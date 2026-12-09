<?php

namespace App\Services\Parity\Score;

use App\Services\Parity\JsonFile;

/**
 * The numbers `parity:score` reports, as written to `parity/scorecard.json`.
 * The tests passing against Rust are kept apart: they feed the baseline, and
 * are too many to list in the scorecard.
 */
final readonly class Scorecard
{
    /**
     * @param  array<string, mixed>  $data  see `ScorecardCalculator::calculate()`
     * @param  list<string>  $passing  test IDs passing against Rust, sorted
     */
    public function __construct(public array $data, public array $passing) {}

    /**
     * @return list<string>
     */
    public function regressions(): array
    {
        return $this->data['baseline']['regressions'];
    }

    public function schemaPercent(): float
    {
        return $this->data['schema']['percent'];
    }

    public function schemaFloor(): float
    {
        return $this->data['schema']['floor'];
    }

    public function encode(): string
    {
        return JsonFile::encode($this->data);
    }
}

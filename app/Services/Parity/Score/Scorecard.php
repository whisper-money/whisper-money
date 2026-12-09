<?php

namespace App\Services\Parity\Score;

use App\Services\Parity\JsonFile;

/**
 * The numbers `parity:score` reports, as written to `parity/scorecard.json`.
 * The tests passing on both sides are kept apart: they feed the baseline, and
 * are too many to list in the scorecard.
 */
final readonly class Scorecard
{
    /**
     * @param  array<string, mixed>  $data  see `ScorecardCalculator::calculate()`
     * @param  list<string>  $passing  test IDs passing against Rust and on PHP, sorted: what may join the baseline
     */
    public function __construct(public array $data, public array $passing) {}

    /**
     * @return list<string>
     */
    public function regressions(): array
    {
        return $this->data['baseline']['regressions'];
    }

    /**
     * Portable tests that passed against Rust without reaching a route Rust implements.
     *
     * @return list<string>
     */
    public function vacuous(): array
    {
        return $this->data['vacuous']['tests'];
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

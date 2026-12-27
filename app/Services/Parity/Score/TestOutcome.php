<?php

namespace App\Services\Parity\Score;

/**
 * How one test ended in a run. A test with a dataset runs once per row but
 * has one ID, so its rows are combined: any failing row fails the test.
 */
enum TestOutcome: string
{
    case Passed = 'passed';
    case Failed = 'failed';
    case Skipped = 'skipped';

    /**
     * The outcome of a test that ended as $this in one row (or shard) and as $other in another.
     */
    public function combine(self $other): self
    {
        return match (true) {
            $this === self::Failed || $other === self::Failed => self::Failed,
            $this === self::Passed || $other === self::Passed => self::Passed,
            default => self::Skipped,
        };
    }
}

<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\Suite;
use App\Services\Parity\Tests\TestScope;

/**
 * tests/Unit exercises PHP classes directly: in-process by definition.
 */
final class UnitSuiteRule implements ClassificationRule
{
    public function reasons(TestScope $test): array
    {
        return $test->suite === Suite::Unit ? [Reason::inProcessOnly('unit-suite')] : [];
    }
}
